import { computed, reactive } from 'vue';
import type { FileItem, StorageDomain } from '../types/api';
import {
  emptyFavoritesBucket,
  favoritesApi,
  normalizeFavoritesBucket,
  type FavoritesBucket,
  type TagDef,
} from '../api/favorites';

/**
 * F13 本机收藏 / 标签 store。
 *
 * 边界（请勿在 UI 里含糊）：
 * - 只读写本机应用数据目录的 favorites.json（经 Tauri 命令 favorites_*），**不写入云端、不跨设备同步**；
 * - 云端列表响应里的 `FileItem.starred / starredAt / userTags` 只作为只读“云端标记”展示，
 *   不参与本机筛选、不写入本机收藏/标签；
 * - 筛选只作用于当前已加载的目录列表（不是云端全量收藏/标签检索）。
 */

export const MAX_TAG_NAME_CHARS = 24;
export const MAX_TAGS_PER_FILE = 20;
export const MAX_TAGS_PER_BUCKET = 200;
export const LOCAL_ONLY_NOTICE = '本机收藏/标签仅保存在此设备，不跨设备同步，也不写回云盘';

export type TagMatchMode = 'any' | 'all';

export interface FavoritesFilter {
  /** 只看本机已收藏 */
  starredOnly: boolean;
  /** 选中的本机标签 id（任一/全部 由 match 决定） */
  tagIds: string[];
  match: TagMatchMode;
}

export interface FavoritesScope {
  domain: StorageDomain | string;
  cloudId: string;
}

interface FavoritesState {
  scope: FavoritesScope;
  bucket: FavoritesBucket;
  loaded: boolean;
  loading: boolean;
  error: string;
  filter: FavoritesFilter;
  /** “本机标签…”对话框 */
  tagDialogOpen: boolean;
  tagTargets: FileItem[];
  /** “管理标签”对话框 */
  managerOpen: boolean;
}

const state = reactive<FavoritesState>({
  scope: { domain: 'personal_new', cloudId: '' },
  bucket: emptyFavoritesBucket(),
  loaded: false,
  loading: false,
  error: '',
  filter: { starredOnly: false, tagIds: [], match: 'any' },
  tagDialogOpen: false,
  tagTargets: [],
  managerOpen: false,
});

// 文件所在目录路径的提供者由 files store 注册（避免两个 store 互相 import 成环）。
let dirPathProvider: () => string = () => '';
export function setFavoritesDirPathProvider(fn: () => string): void {
  dirPathProvider = fn;
}

let loadSeq = 0;
let queue: Promise<unknown> = Promise.resolve();

/** 所有写操作串行执行：保证“乐观更新 → 失败回滚”不会被并发响应打乱。 */
function serialize<T>(task: () => Promise<T>): Promise<T> {
  const run = queue.then(task, task);
  queue = run.then(
    () => undefined,
    () => undefined,
  );
  return run;
}

function cloneBucket(b: FavoritesBucket): FavoritesBucket {
  return JSON.parse(JSON.stringify(b)) as FavoritesBucket;
}

function sameScope(a: FavoritesScope, b: FavoritesScope): boolean {
  return a.domain === b.domain && a.cloudId === b.cloudId;
}

function effectiveCloudId(domain: string, cloudId: string | null | undefined): string {
  return domain === 'family' || domain === 'group' ? (cloudId || '').trim() : '';
}

/** 把 Tauri/JS 错误转成可读文本（去掉 ERR_* 前缀码之外的包装）。 */
export function favoritesErrorText(e: unknown): string {
  const raw = typeof e === 'string' ? e : e instanceof Error ? e.message : String(e ?? '');
  const s = raw.trim();
  if (!s) return '操作失败，请稍后重试';
  const idx = s.indexOf(':');
  if (idx > 0 && s.startsWith('ERR_')) return s.slice(idx + 1).trim() || s;
  return s;
}

// ───────────────────────── 标签名规范化（与 Rust normalize_tag_name 对齐的本地预校验） ─────────────────────────

export function tagKey(name: string): string {
  return name.trim().toLowerCase();
}

/**
 * 本地预校验 + 规范化标签名（后端仍是最终权威）：
 * - 空白（含制表符/换行/全角空格/U+0085）折叠为单个 ASCII 空格并去首尾；
 * - 其余控制字符拒绝；特殊字符（# / emoji 引号 <script> 文本等）原样保留，UI 只用文本插值渲染；
 * - 非空且按 Unicode 码点计数 ≤ 24。
 */
export function normalizeTagName(raw: string): { name: string } | { error: string } {
  let out = '';
  let pendingSpace = false;
  for (const ch of String(raw ?? '')) {
    const isWhitespace = /\s/.test(ch) || ch === '\u0085';
    if (isWhitespace) {
      if (out) pendingSpace = true;
      continue;
    }
    const code = ch.codePointAt(0) ?? 0;
    if (code < 0x20 || code === 0x7f || (code >= 0x80 && code <= 0x9f)) {
      return { error: '标签名不能包含控制字符' };
    }
    if (pendingSpace) {
      out += ' ';
      pendingSpace = false;
    }
    out += ch;
  }
  if (!out) return { error: '标签名不能为空' };
  const count = [...out].length;
  if (count > MAX_TAG_NAME_CHARS) {
    return { error: `标签名最多 ${MAX_TAG_NAME_CHARS} 个字符（当前 ${count} 个）` };
  }
  return { name: out };
}

// ───────────────────────── 纯函数：筛选与匹配（可单测） ─────────────────────────

export function isFavoritesFilterActive(filter: FavoritesFilter): boolean {
  return filter.starredOnly || filter.tagIds.length > 0;
}

/**
 * 判断一个文件是否命中本机收藏/标签筛选（只看本机 bucket，不看云端 starred/userTags）。
 * - starredOnly：必须在本机收藏里；
 * - tagIds 非空：match='any' 命中任一标签，match='all' 必须同时具备全部选中标签。
 */
export function matchesFavoritesFilter(item: FileItem, filter: FavoritesFilter, bucket: FavoritesBucket): boolean {
  if (!isFavoritesFilterActive(filter)) return true;
  if (filter.starredOnly && !bucket.favorites[item.id]) return false;
  if (filter.tagIds.length) {
    const ids = bucket.fileTags[item.id] || [];
    if (filter.match === 'all') {
      if (!filter.tagIds.every((id) => ids.includes(id))) return false;
    } else if (!filter.tagIds.some((id) => ids.includes(id))) {
      return false;
    }
  }
  return true;
}

export function filterByFavorites(items: FileItem[], filter: FavoritesFilter, bucket: FavoritesBucket): FileItem[] {
  if (!isFavoritesFilterActive(filter)) return items;
  return items.filter((it) => matchesFavoritesFilter(it, filter, bucket));
}

/** files store 的 visibleItems 调用：按 store 当前筛选过滤已加载列表（无筛选时原样返回）。 */
export function applyFavoritesFilter(items: FileItem[]): FileItem[] {
  if (state.scope.domain === 'share') return items;
  return filterByFavorites(items, state.filter, state.bucket);
}

export function useFavoritesStore() {
  const favoriteCount = computed(() => Object.keys(state.bucket.favorites).length);
  const tagNameById = computed<Record<string, string>>(() => {
    const m: Record<string, string> = {};
    for (const t of state.bucket.tags) m[t.id] = t.name;
    return m;
  });
  const filterActive = computed(() => isFavoritesFilterActive(state.filter));

  /** 每个标签被多少个已加载/曾打标的文件使用（仅用于文案展示，不承诺全量）。 */
  function tagUsageCount(tagId: string): number {
    let n = 0;
    for (const ids of Object.values(state.bucket.fileTags)) if (ids.includes(tagId)) n++;
    return n;
  }

  function isFavorite(fileId: string): boolean {
    return Boolean(state.bucket.favorites[fileId]);
  }

  function tagsOf(fileId: string): TagDef[] {
    const ids = state.bucket.fileTags[fileId] || [];
    const out: TagDef[] = [];
    for (const id of ids) {
      const t = state.bucket.tags.find((x) => x.id === id);
      if (t) out.push(t);
    }
    return out;
  }

  /**
   * 切换作用域（账号由后端推导；这里只跟踪域与 cloudId 以读取对应本机桶）。
   * 作用域变化时清空筛选（避免把 A 域的标签筛选带到 B 域），同一作用域且已加载则幂等返回。
   */
  async function syncScope(domain: StorageDomain | string = 'personal_new', cloudId = ''): Promise<void> {
    const next: FavoritesScope = { domain, cloudId: effectiveCloudId(domain, cloudId) };
    const changed = !sameScope(next, state.scope);
    if (!changed && state.loaded) return;
    state.scope = next;
    if (changed) {
      state.filter.starredOnly = false;
      state.filter.tagIds = [];
      state.filter.match = 'any';
      state.error = '';
      state.tagDialogOpen = false;
      state.managerOpen = false;
      state.tagTargets = [];
    }
    if (domain === 'share') {
      loadSeq++;
      state.bucket = emptyFavoritesBucket();
      state.loaded = true;
      state.loading = false;
      return;
    }
    const my = ++loadSeq;
    state.loading = true;
    try {
      const res = await favoritesApi.get({ domain, cloudId: next.cloudId || null });
      if (my !== loadSeq) return;
      state.bucket = normalizeFavoritesBucket(res);
      state.loaded = true;
      state.error = '';
      const valid = new Set(state.bucket.tags.map((t) => t.id));
      state.filter.tagIds = state.filter.tagIds.filter((id) => valid.has(id));
    } catch (e) {
      if (my !== loadSeq) return;
      state.loaded = true;
      state.error = favoritesErrorText(e);
    } finally {
      if (my === loadSeq) state.loading = false;
    }
  }

  /** 登出/切换账号前调用：丢弃内存中的上一账号数据与筛选。 */
  function resetFavorites(): void {
    loadSeq++;
    queue = Promise.resolve();
    state.scope = { domain: 'personal_new', cloudId: '' };
    state.bucket = emptyFavoritesBucket();
    state.loaded = false;
    state.loading = false;
    state.error = '';
    state.filter.starredOnly = false;
    state.filter.tagIds = [];
    state.filter.match = 'any';
    state.tagDialogOpen = false;
    state.tagTargets = [];
    state.managerOpen = false;
  }

  // ───────────────────────── 收藏切换（乐观更新 + 失败回滚 + 串行） ─────────────────────────

  async function toggleStar(item: FileItem, explicit?: boolean): Promise<boolean> {
    return serialize(async () => {
      const scope = { ...state.scope };
      if (scope.domain === 'share') {
        state.error = '分享浏览视图不支持本机收藏与标签';
        return false;
      }
      const prev = state.bucket;
      const wasFav = Boolean(prev.favorites[item.id]);
      const starred = explicit === undefined ? !wasFav : explicit;
      if (starred === wasFav) return true; // 幂等：目标状态已满足，不重复发请求
      const dirPath = dirPathProvider();
      const next = cloneBucket(prev);
      if (starred) {
        next.favorites[item.id] = {
          fileId: item.id,
          name: item.name,
          isDir: item.isDir,
          dirPath,
          favoritedAt: Date.now(),
        };
      } else {
        delete next.favorites[item.id];
      }
      state.bucket = next;
      state.error = '';
      try {
        const res = await favoritesApi.setStar(scope, {
          fileId: item.id,
          name: item.name,
          isDir: item.isDir,
          dirPath,
          starred,
        });
        if (sameScope(scope, state.scope)) state.bucket = normalizeFavoritesBucket(res);
        return true;
      } catch (e) {
        if (sameScope(scope, state.scope)) state.bucket = prev;
        state.error = favoritesErrorText(e);
        return false;
      }
    });
  }

  /** 批量收藏/取消收藏；全部成功才返回 true，任一项失败即停止并保留已完成项。 */
  async function toggleStarMany(items: FileItem[]): Promise<boolean> {
    if (!items.length) return true;
    // 目标：全部已收藏则全部取消，否则全部收藏（让混合选择收敛到统一状态）。
    const target = !items.every((it) => isFavorite(it.id));
    for (const it of items) {
      const ok = await toggleStar(it, target);
      if (!ok) return false;
    }
    return true;
  }

  // ───────────────────────── 标签 CRUD ─────────────────────────

  async function createTag(raw: string): Promise<boolean> {
    return serialize(async () => {
      const scope = { ...state.scope };
      if (scope.domain === 'share') {
        state.error = '分享浏览视图不支持本机收藏与标签';
        return false;
      }
      const norm = normalizeTagName(raw);
      if ('error' in norm) {
        state.error = norm.error;
        return false;
      }
      const name = norm.name;
      const key = tagKey(name);
      if (state.bucket.tags.some((t) => tagKey(t.name) === key)) {
        state.error = `标签「${name}」已存在`;
        return false;
      }
      if (state.bucket.tags.length >= MAX_TAGS_PER_BUCKET) {
        state.error = `本机标签数量已达上限（${MAX_TAGS_PER_BUCKET} 个）`;
        return false;
      }
      state.error = '';
      try {
        const res = await favoritesApi.createTag(scope, name);
        if (!sameScope(scope, state.scope)) return true;
        state.bucket = normalizeFavoritesBucket(res);
        return true;
      } catch (e) {
        state.error = favoritesErrorText(e);
        return false;
      }
    });
  }

  async function renameTag(tagId: string, raw: string): Promise<boolean> {
    return serialize(async () => {
      const scope = { ...state.scope };
      if (scope.domain === 'share') {
        state.error = '分享浏览视图不支持本机收藏与标签';
        return false;
      }
      const norm = normalizeTagName(raw);
      if ('error' in norm) {
        state.error = norm.error;
        return false;
      }
      const name = norm.name;
      const target = state.bucket.tags.find((t) => t.id === tagId);
      if (!target) {
        state.error = '标签不存在或已被删除';
        return false;
      }
      const key = tagKey(name);
      if (state.bucket.tags.some((t) => t.id !== tagId && tagKey(t.name) === key)) {
        state.error = `标签「${name}」已存在`;
        return false;
      }
      if (target.name === name) return true; // 幂等：名称未变不发请求
      const prev = state.bucket;
      const next = cloneBucket(prev);
      const nt = next.tags.find((t) => t.id === tagId);
      if (nt) nt.name = name;
      state.bucket = next;
      state.error = '';
      try {
        const res = await favoritesApi.renameTag(scope, tagId, name);
        if (sameScope(scope, state.scope)) state.bucket = normalizeFavoritesBucket(res);
        return true;
      } catch (e) {
        if (sameScope(scope, state.scope)) state.bucket = prev;
        state.error = favoritesErrorText(e);
        return false;
      }
    });
  }

  async function deleteTag(tagId: string): Promise<boolean> {
    return serialize(async () => {
      const scope = { ...state.scope };
      if (scope.domain === 'share') {
        state.error = '分享浏览视图不支持本机收藏与标签';
        return false;
      }
      const prev = state.bucket;
      if (!prev.tags.some((t) => t.id === tagId)) {
        state.error = '标签不存在或已被删除';
        return false;
      }
      const prevFilterTagIds = [...state.filter.tagIds];
      const next = cloneBucket(prev);
      next.tags = next.tags.filter((t) => t.id !== tagId);
      for (const fid of Object.keys(next.fileTags)) {
        const kept = next.fileTags[fid].filter((id) => id !== tagId);
        if (kept.length) next.fileTags[fid] = kept;
        else delete next.fileTags[fid];
      }
      state.bucket = next;
      state.filter.tagIds = state.filter.tagIds.filter((id) => id !== tagId);
      state.error = '';
      try {
        const res = await favoritesApi.deleteTag(scope, tagId);
        if (sameScope(scope, state.scope)) state.bucket = normalizeFavoritesBucket(res);
        return true;
      } catch (e) {
        if (sameScope(scope, state.scope)) {
          state.bucket = prev;
          state.filter.tagIds = prevFilterTagIds;
        }
        state.error = favoritesErrorText(e);
        return false;
      }
    });
  }

  // ───────────────────────── 文件 ↔ 标签 ─────────────────────────

  /** 覆盖设置某文件的标签集合（未知/重复 id 自动剔除；空数组=清空该文件标签，不影响收藏）。 */
  async function setFileTags(fileId: string, tagIds: string[]): Promise<boolean> {
    return serialize(async () => {
      const scope = { ...state.scope };
      if (scope.domain === 'share') {
        state.error = '分享浏览视图不支持本机收藏与标签';
        return false;
      }
      const valid = new Set(state.bucket.tags.map((t) => t.id));
      const dedup = [...new Set(tagIds)].filter((id) => valid.has(id));
      if (dedup.length > MAX_TAGS_PER_FILE) {
        state.error = `单个文件最多 ${MAX_TAGS_PER_FILE} 个标签`;
        return false;
      }
      const prev = state.bucket;
      const next = cloneBucket(prev);
      if (dedup.length) next.fileTags[fileId] = dedup;
      else delete next.fileTags[fileId];
      state.bucket = next;
      state.error = '';
      try {
        const res = await favoritesApi.setFileTags(scope, fileId, dedup);
        if (sameScope(scope, state.scope)) state.bucket = normalizeFavoritesBucket(res);
        return true;
      } catch (e) {
        if (sameScope(scope, state.scope)) state.bucket = prev;
        state.error = favoritesErrorText(e);
        return false;
      }
    });
  }

  async function addTagToFile(fileId: string, tagId: string): Promise<boolean> {
    if (!state.bucket.tags.some((t) => t.id === tagId)) {
      state.error = '标签不存在或已被删除';
      return false;
    }
    const cur = state.bucket.fileTags[fileId] || [];
    if (cur.includes(tagId)) return true; // 幂等
    if (cur.length >= MAX_TAGS_PER_FILE) {
      state.error = `单个文件最多 ${MAX_TAGS_PER_FILE} 个标签`;
      return false;
    }
    return setFileTags(fileId, [...cur, tagId]);
  }

  async function removeTagFromFile(fileId: string, tagId: string): Promise<boolean> {
    const cur = state.bucket.fileTags[fileId] || [];
    if (!cur.includes(tagId)) return true; // 幂等
    return setFileTags(
      fileId,
      cur.filter((id) => id !== tagId),
    );
  }

  /** 批量给多个文件加上/移除同一标签（用于右键/批量对话框）。 */
  async function setTagForFiles(files: FileItem[], tagId: string, on: boolean): Promise<boolean> {
    let allOk = true;
    for (const f of files) {
      const ok = on ? await addTagToFile(f.id, tagId) : await removeTagFromFile(f.id, tagId);
      if (!ok) {
        allOk = false;
        break;
      }
    }
    return allOk;
  }

  /**
   * 为多个文件新建并打标签：若同名（trim + 忽略大小写）标签已存在则直接复用，不重复创建。
   * 返回是否全部成功；校验失败时不会发任何请求。
   */
  async function createTagAndAssign(raw: string, files: FileItem[]): Promise<boolean> {
    const norm = normalizeTagName(raw);
    if ('error' in norm) {
      state.error = norm.error;
      return false;
    }
    const key = tagKey(norm.name);
    let tagId = state.bucket.tags.find((t) => tagKey(t.name) === key)?.id;
    if (!tagId) {
      const ok = await createTag(norm.name);
      if (!ok) return false;
      tagId = state.bucket.tags.find((t) => tagKey(t.name) === key)?.id;
    }
    if (!tagId) {
      state.error = '标签创建失败';
      return false;
    }
    return setTagForFiles(files, tagId, true);
  }

  // ───────────────────────── 筛选与对话框状态 ─────────────────────────

  function toggleStarFilter(): void {
    state.filter.starredOnly = !state.filter.starredOnly;
  }

  function toggleTagFilter(tagId: string): void {
    const idx = state.filter.tagIds.indexOf(tagId);
    if (idx >= 0) state.filter.tagIds.splice(idx, 1);
    else state.filter.tagIds.push(tagId);
  }

  function setTagMatch(mode: TagMatchMode): void {
    state.filter.match = mode;
  }

  function clearFilter(): void {
    state.filter.starredOnly = false;
    state.filter.tagIds = [];
    state.filter.match = 'any';
  }

  function openTagDialog(targets: FileItem[]): void {
    if (state.scope.domain === 'share') {
      state.error = '分享浏览视图不支持本机收藏与标签';
      return;
    }
    state.tagTargets = [...targets];
    state.tagDialogOpen = true;
  }

  function closeTagDialog(): void {
    state.tagDialogOpen = false;
    state.tagTargets = [];
  }

  function openManager(): void {
    if (state.scope.domain === 'share') {
      state.error = '分享浏览视图不支持本机收藏与标签';
      return;
    }
    state.managerOpen = true;
  }

  function closeManager(): void {
    state.managerOpen = false;
  }

  function clearError(): void {
    state.error = '';
  }

  return {
    state,
    favoriteCount,
    tagNameById,
    filterActive,
    tagUsageCount,
    isFavorite,
    tagsOf,
    syncScope,
    resetFavorites,
    toggleStar,
    toggleStarMany,
    createTag,
    renameTag,
    deleteTag,
    setFileTags,
    addTagToFile,
    removeTagFromFile,
    setTagForFiles,
    createTagAndAssign,
    toggleStarFilter,
    toggleTagFilter,
    setTagMatch,
    clearFilter,
    openTagDialog,
    closeTagDialog,
    openManager,
    closeManager,
    clearError,
  };
}
