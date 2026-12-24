import type { BatchOpResult, FileItem } from '../types/api';
import { parseIpcError } from './error';

export type SortKey = 'name' | 'size' | 'time';
export type SortDir = 'asc' | 'desc';

export interface SortState {
  key: SortKey;
  dir: SortDir;
}

export function sortItems(items: FileItem[], sort: SortState): FileItem[] {
  const dirMul = sort.dir === 'asc' ? 1 : -1;
  return [...items].sort((a, b) => {
    if (a.isDir !== b.isDir) return a.isDir ? -1 : 1;
    let cmp = 0;
    if (sort.key === 'name') {
      cmp = a.name.localeCompare(b.name, 'zh-CN', { numeric: true, sensitivity: 'base' });
    } else if (sort.key === 'size') {
      cmp = (a.size || 0) - (b.size || 0);
    } else {
      const ta = Date.parse(a.updated || a.created || '') || 0;
      const tb = Date.parse(b.updated || b.created || '') || 0;
      cmp = ta - tb;
    }
    if (cmp === 0) cmp = a.name.localeCompare(b.name, 'zh-CN', { numeric: true, sensitivity: 'base' });
    return cmp * dirMul;
  });
}

export function filterItems(items: FileItem[], query: string): FileItem[] {
  const q = query.trim().toLowerCase();
  if (!q) return items;
  return items.filter((it) => it.name.toLowerCase().includes(q));
}

export function toggleSelection(current: string[], id: string, selected: boolean): string[] {
  const set = new Set(current);
  if (selected) set.add(id);
  else set.delete(id);
  return [...set];
}

export function rangeSelection(visibleIds: string[], anchorId: string | null, targetId: string, existing: string[]): string[] {
  if (!anchorId) return toggleSelection(existing, targetId, true);
  const from = visibleIds.indexOf(anchorId);
  const to = visibleIds.indexOf(targetId);
  if (from < 0 || to < 0) return toggleSelection(existing, targetId, true);
  const [lo, hi] = from <= to ? [from, to] : [to, from];
  const set = new Set(existing);
  for (const id of visibleIds.slice(lo, hi + 1)) set.add(id);
  return [...set];
}

export function validateFileName(name: string, existingNames: string[] = []): string {
  const trimmed = name.trim();
  if (!trimmed) return '名称不能为空';
  if (/[\\/:*?"<>|]/.test(trimmed)) return '名称不能包含 \\ / : * ? " < > | 字符';
  if (trimmed.endsWith('.') || trimmed.endsWith(' ')) return '名称不能以空格或点号结尾';
  if (trimmed.length > 180) return '名称长度不能超过 180 个字符';
  if (existingNames.includes(trimmed)) return '当前目录已存在同名项目';
  return '';
}

export function joinRemotePath(parent: string, name: string): string {
  const base = (parent || '/').replace(/\/+$/, '');
  return `${base || ''}/${name}`;
}

export function parentRemotePath(path: string): string {
  const norm = (path || '/').replace(/\/+$/, '');
  if (!norm || norm === '') return '/';
  const idx = norm.lastIndexOf('/');
  return idx <= 0 ? '/' : norm.slice(0, idx);
}

export function basenameRemote(path: string): string {
  const parts = path.split('/').filter(Boolean);
  return parts[parts.length - 1] || path;
}

export function isInvalidMoveTarget(sources: Pick<FileItem, 'name' | 'isDir'>[], currentDir: string, targetDir: string, copy: boolean): string {
  const cleanTarget = targetDir.replace(/\/+$/, '') || '/';
  if (!cleanTarget.startsWith('/')) return '请输入以 / 开头的绝对路径';
  if (!copy && cleanTarget === currentDir.replace(/\/+$/, '')) {
    return '源文件已在该目录下，无需移动到同一位置';
  }
  const targetLower = cleanTarget.toLowerCase();
  for (const s of sources) {
    if (!s.isDir) continue;
    const srcFull = joinRemotePath(currentDir, s.name).toLowerCase();
    if (targetLower === srcFull || targetLower.startsWith(srcFull + '/')) {
      return '不能将文件夹移动/复制到它自己或其子文件夹中';
    }
  }
  return '';
}

export interface BatchSummary {
  allOk: boolean;
  title: string;
  details: { path: string; reason: string }[];
}

export function summarizeBatch(res: BatchOpResult, actionLabel: string): BatchSummary {
  const failCount = res.failed.length;
  const details = res.failed.map((f) => ({ path: f.path, reason: parseIpcError(f.error).message }));
  if (failCount === 0) {
    return { allOk: true, title: `${actionLabel}成功 ${res.succeeded} 项`, details: [] };
  }
  if (res.succeeded === 0) {
    return { allOk: false, title: `${actionLabel}失败：${failCount} 项均未完成（首个原因：${details[0].reason}）`, details };
  }
  return {
    allOk: false,
    title: `成功 ${res.succeeded} 项，失败 ${failCount} 项：${details[0].reason}`,
    details,
  };
}
