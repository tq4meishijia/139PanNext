// “我的分享”前端纯函数：时间格式化、状态判定、复制文本拼装。
// 注意：这些函数可能处理真实链接与提取码，任何情况下都不打印到控制台或日志。
import type { ShareCopyField, ShareLink } from '../types/shareManage';

export const SHARE_MAX_ITEMS = 50;
export const SHARE_MAX_REVOKE = 50;
/** 列表分页大小（后端允许 1..=100；前端用 20 以支持“加载更多”）。 */
export const SHARE_PAGE_SIZE = 20;

export type ShareStatusKey = 'active' | 'expired' | 'invalid';

export interface ShareStatusInfo {
  key: ShareStatusKey;
  label: string;
}

function pad2(n: number): string {
  return String(n).padStart(2, '0');
}

/** 本地时区的 YYYY-MM-DD HH:mm；0 / 非法值返回“—”。 */
export function formatShareDate(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return '—';
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) return '—';
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

/**
 * 判定分享状态：
 * - 服务端失效标记（isInvalid / status=expired），或 expireTime 已到 → 已过期 / 已失效；
 * - 否则 → 有效。
 */
export function shareStatus(
  link: Pick<ShareLink, 'status' | 'isInvalid' | 'expireTime'>,
  nowMs: number = Date.now(),
): ShareStatusInfo {
  const expiredByTime = link.expireTime > 0 && nowMs >= link.expireTime;
  if (link.isInvalid || link.status === 'expired') {
    return expiredByTime ? { key: 'expired', label: '已过期' } : { key: 'invalid', label: '已失效' };
  }
  if (expiredByTime) return { key: 'expired', label: '已过期' };
  return { key: 'active', label: '有效' };
}

/** 分享有效期文案：0 表示永久有效。 */
export function shareExpiryText(link: Pick<ShareLink, 'expireTime'>): string {
  if (!Number.isFinite(link.expireTime) || link.expireTime <= 0) return '永久有效';
  return `有效期至 ${formatShareDate(link.expireTime)}`;
}

/** 列表展示名称：服务端未返回名称时回退到“未命名分享”（不展示链接 ID 或提取码）。 */
export function shareDisplayName(link: Pick<ShareLink, 'name'>): string {
  const name = (link.name || '').trim();
  return name || '未命名分享';
}

/**
 * 拼装复制到剪贴板的文本。
 * - url：仅链接；code：仅提取码；both：两者都有时 `链接：<url> 提取码：<code>`，无提取码时仅链接。
 */
export function composeShareCopyText(
  url: string,
  passwd: string,
  field: ShareCopyField,
): string {
  const u = (url || '').trim();
  const p = (passwd || '').trim();
  if (field === 'url') return u;
  if (field === 'code') return p;
  if (!p) return u;
  if (!u) return `提取码：${p}`;
  return `链接：${u} 提取码：${p}`;
}

/** 列表页尾文案：显示已加载条数，以及服务端给出的总数（若更多）。 */
export function shareRangeText(loadedCount: number, total: number): string {
  const loaded = Math.max(0, loadedCount);
  const serverTotal = Math.max(loaded, Number.isFinite(total) ? total : loaded);
  if (serverTotal > loaded) return `已显示 ${loaded} 条，共 ${serverTotal} 条`;
  return `已显示 ${loaded} 条`;
}
