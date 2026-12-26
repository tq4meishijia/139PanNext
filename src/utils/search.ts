/**
 * F05 全盘搜索的纯函数工具：关键词校验、结果定位（namePath/idPath/parentFileId → 面包屑），
 * 以及把搜索结果转为既有 FileItem（复用下载/直链逻辑）。
 *
 * 定位策略（只基于实测字段，不猜服务端接口）：
 * - 文件夹：直接以结果 fileId 作为目标目录的 folderId（`list_dir` 按 ID 列目录）；
 * - 文件：定位到父目录——优先用 `parentFileId`（"root"/"/" 等视为根目录回退 `resolve("/")`），
 *   没有 parentFileId 时退回 namePath 的父路径（由后端 resolve）。
 * - 面包屑展示名来自 namePath；中间层级能从 idPath 对齐出 ID 时一并带上（点击中间面包屑可直接按 ID 列目录），
 *   对齐不了就不带 folderId（点击时由后端按名称路径 resolve，属尽力而为，不伪造层级）。
 */
import type { Crumb } from './breadcrumb';
import type { FileItem, SearchFileItem, SearchTypeFilter } from '../types/api';

/** 与后端 `KEYWORD_MAX_CHARS` 一致（按 Unicode 码点计数）。 */
export const SEARCH_KEYWORD_MAX_CHARS = 100;
/** 输入防抖时长（毫秒）。 */
export const SEARCH_DEBOUNCE_MS = 300;
/** 与后端 `PAGE_SIZE_DEFAULT` 一致。 */
export const SEARCH_PAGE_SIZE = 50;
/** 与后端 `PAGE_SIZE_MAX` 一致。 */
export const SEARCH_PAGE_SIZE_MAX = 100;

const ROOT_PARENT_IDS = new Set(['', 'root', '/', '0', 'null', 'undefined']);

/** 去首尾空白（与后端 normalize_keyword 的 trim 一致，不改动内部字符）。 */
export function normalizeSearchKeyword(raw: unknown): string {
  return typeof raw === 'string' ? raw.trim() : '';
}

/**
 * 校验关键词；返回 `{ keyword, error }`。`keyword` 为空表示「空关键词」（回到原目录视图，不是错误）。
 * 规则与后端一致：非空（trim 后）、最多 100 个 Unicode 字符、不允许控制字符。
 */
export function validateSearchKeyword(raw: unknown): { keyword: string; error: string } {
  const keyword = normalizeSearchKeyword(raw);
  if (!keyword) return { keyword: '', error: '' };
  if (Array.from(keyword).length > SEARCH_KEYWORD_MAX_CHARS) {
    return { keyword, error: `搜索关键词过长（最多 ${SEARCH_KEYWORD_MAX_CHARS} 个字符）` };
  }
  // 控制字符（\u0000-\u001f、\u007f）在输入框里几乎不可见，提前拦截；其余特殊字符原样透传
  for (const ch of keyword) {
    const code = ch.codePointAt(0) ?? 0;
    if (code < 0x20 || code === 0x7f) {
      return { keyword, error: '搜索关键词包含非法控制字符' };
    }
  }
  return { keyword, error: '' };
}

/** 判断 parentFileId 是否表示根目录（服务端可能是 "root"、"/"、空串或 "0"）。 */
export function isRootParentId(id: string | null | undefined): boolean {
  return ROOT_PARENT_IDS.has(String(id ?? '').trim().toLowerCase());
}

/** 类型筛选的展示文案。 */
export function searchTypeLabel(filter: SearchTypeFilter): string {
  return filter === 'folder' ? '仅文件夹' : filter === 'file' ? '仅文件' : '全部';
}

/** 把搜索结果转为既有 FileItem，供下载队列 / 直链对话框复用（搜索仅覆盖个人云新版）。 */
export function searchItemToFileItem(item: SearchFileItem): FileItem {
  return {
    id: item.id,
    name: item.name || item.id,
    size: typeof item.size === 'number' && Number.isFinite(item.size) && item.size > 0 ? item.size : 0,
    isDir: Boolean(item.isDir),
    created: '',
    updated: item.updated || '',
    thumb: '',
    path: null,
    md5: null,
  };
}

function splitPath(p: string | null | undefined): string[] {
  return String(p ?? '')
    .split('/')
    .map((s) => s.trim())
    .filter(Boolean);
}

function makeRootCrumb(): Crumb {
  return { name: '根目录', path: '/' };
}

/**
 * 由搜索结果构造目标位置的面包屑。
 * 返回值 `crumbs` 首项恒为根目录；末项即 `list_dir` 要打开的目录（带 folderId 或 path 之一）。
 */
export function buildSearchResultLocation(item: SearchFileItem): { crumbs: Crumb[] } {
  const fallbackName = item.name || item.id || '搜索结果';
  const nameSegs = splitPath(item.namePath);
  const idSegs = splitPath(item.idPath);

  // 完整名称链（含条目自身）：namePath 末段等于条目名时直接使用，否则把条目名补在末尾
  const hasSelf = nameSegs.length > 0 && (nameSegs[nameSegs.length - 1] === item.name || !item.name);
  const fullNames = hasSelf ? [...nameSegs] : [...nameSegs, fallbackName];
  if (!fullNames.length) fullNames.push(fallbackName);

  // 祖先 ID 对齐（从末尾对齐）：先去掉代表条目自身的那个 ID
  let ancestorIds = [...idSegs];
  if (ancestorIds.length) {
    const lastId = ancestorIds[ancestorIds.length - 1];
    if (lastId === item.id) ancestorIds = ancestorIds.slice(0, -1);
    else if (ancestorIds.length >= fullNames.length) ancestorIds = ancestorIds.slice(0, -1);
  }
  const ancestorCount = fullNames.length - 1;
  const alignedAncestorIds: (string | undefined)[] = new Array(ancestorCount).fill(undefined);
  for (let i = 0; i < Math.min(ancestorCount, ancestorIds.length); i++) {
    alignedAncestorIds[ancestorCount - 1 - i] = ancestorIds[ancestorIds.length - 1 - i];
  }

  // 目标（要列出的）目录：文件夹=自身；文件=父目录
  const targetNames = item.isDir ? fullNames : fullNames.slice(0, -1);
  const crumbs: Crumb[] = [makeRootCrumb()];
  let acc = '';
  for (let i = 0; i < targetNames.length; i++) {
    const name = targetNames[i];
    acc += '/' + name;
    const isTarget = i === targetNames.length - 1;
    const alignedId = i < ancestorCount ? alignedAncestorIds[i] : item.isDir ? item.id : undefined;
    let folderId: string | undefined;
    if (isTarget) {
      if (item.isDir) {
        folderId = item.id || alignedId;
      } else if (!isRootParentId(item.parentFileId)) {
        folderId = item.parentFileId.trim();
      } else {
        folderId = alignedId;
      }
    } else {
      folderId = alignedId;
    }
    crumbs.push(folderId ? { name, path: acc, folderId } : { name, path: acc });
  }

  if (!item.isDir && !targetNames.length) {
    // 文件没有可用的名称路径：父目录非根时按 parentFileId 直接打开（中性名称，不伪造目录名）
    if (!isRootParentId(item.parentFileId)) {
      return { crumbs: [makeRootCrumb(), { name: '所在目录', path: '', folderId: item.parentFileId.trim() }] };
    }
    // 文件直接位于根目录：与既有根目录视图一致（不带 folderId → 后端 resolve("/")）
    return { crumbs };
  }

  return { crumbs };
}
