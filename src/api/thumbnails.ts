/**
 * F22-A 缩略图缓存 API：调用 Rust 端持久缩略图缓存（AppData/cache/thumbnails）。
 * 前端只传云盘返回的缩略图 URL（fileId + updatedAt + url），Rust 端再次校验 HTTPS/主机白名单，
 * 返回 data URL；前端不直接请求云端图片，避免绕过缓存与 CSP。
 */
import { invokeCmd } from './client';

export interface ThumbnailResult {
  /** 可直接用于 <img src> 的 data URL（image/*） */
  dataUrl: string;
  mimeType: string;
  bytes: number;
  /** true 表示本次来自磁盘缓存（或内存缓存），未重新下载 */
  cacheHit: boolean;
}

export interface ThumbnailCacheStats {
  entries: number;
  totalBytes: number;
  maxBytes: number;
  ttlSeconds: number;
  hits: number;
  misses: number;
  downloads: number;
  failures: number;
  evictions: number;
  expiredRemoved: number;
  corruptedRemoved: number;
  dirAvailable: boolean;
  lastCleanupAtMs: number;
}

export interface ThumbnailClearResult {
  removedEntries: number;
  freedBytes: number;
}

export const thumbnailsApi = {
  get: (fileId: string, updated: string, url: string) =>
    invokeCmd<ThumbnailResult>('f22_get_thumbnail', { fileId, updated, url }),
  stats: () => invokeCmd<ThumbnailCacheStats>('f22_get_thumbnail_cache_stats'),
  clearCache: () => invokeCmd<ThumbnailClearResult>('f22_clear_thumbnail_cache'),
};
