import type { DownloadStatus, TransferStatus } from '../types/api';

export interface DownloadStatusMeta {
  label: string;
  bg: string;
  ink: string;
}

export function downloadStatusMeta(status: DownloadStatus): DownloadStatusMeta {
  switch (status) {
    case 'active':
      return { label: '下载中', bg: 'var(--accent-soft)', ink: 'var(--accent-ink)' };
    case 'waiting':
      return { label: '排队中', bg: 'var(--surface-inset)', ink: 'var(--ink-secondary)' };
    case 'paused':
      return { label: '已暂停', bg: 'var(--warning-bg)', ink: 'var(--warning-ink)' };
    case 'complete':
      return { label: '已完成', bg: 'var(--success-bg)', ink: 'var(--success-ink)' };
    case 'error':
      return { label: '出错', bg: 'var(--danger-bg)', ink: 'var(--danger-ink)' };
    case 'removed':
      return { label: '已移除', bg: 'var(--surface-inset)', ink: 'var(--muted)' };
  }
}

export function transferStatusMeta(status: TransferStatus): DownloadStatusMeta {
  switch (status) {
    case 'queued':
      return { label: '排队中', bg: 'var(--surface-inset)', ink: 'var(--ink-secondary)' };
    case 'running':
      return { label: '上传中', bg: 'var(--accent-soft)', ink: 'var(--accent-ink)' };
    case 'paused':
      return { label: '已暂停', bg: 'var(--warning-bg)', ink: 'var(--warning-ink)' };
    case 'completed':
      return { label: '已完成', bg: 'var(--success-bg)', ink: 'var(--success-ink)' };
    case 'failed':
      return { label: '失败', bg: 'var(--danger-bg)', ink: 'var(--danger-ink)' };
    case 'canceled':
      return { label: '已取消', bg: 'var(--surface-inset)', ink: 'var(--muted)' };
  }
}

export function progressPercent(progress: number | undefined | null): number {
  const p = typeof progress === 'number' && Number.isFinite(progress) ? progress : 0;
  return Math.round(Math.min(1, Math.max(0, p)) * 100);
}

export function downloadErrorText(errorCode?: string | null, errorMessage?: string | null): string {
  if (errorMessage) return errorMessage;
  const code = errorCode || '';
  switch (code) {
    case '1':
      return '网络连接超时';
    case '3':
    case '22':
      return '下载链接已过期（403），可重试换链';
    case '5':
    case '8':
    case '9':
      return '磁盘剩余空间不足，无法继续下载';
    case '6':
    case '7':
      return '保存路径无效或包含非法字符';
    case '11':
    case '12':
      return '目标文件已存在或无法写入';
    case '4':
    case '14':
      return '网络连接中断';
    default:
      return code ? `下载失败（错误码 ${code}），点击重试` : '下载失败，点击重试';
  }
}

export interface UrlParseResult {
  urls: string[];
  invalidLines: { line: number; text: string }[];
  duplicateCount: number;
  duplicates: string[];
}

export function parseUrlInput(text: string): UrlParseResult {
  const lines = text.split(/\r?\n/);
  const urls: string[] = [];
  const invalidLines: { line: number; text: string }[] = [];
  const duplicates: string[] = [];
  const seen = new Set<string>();
  let duplicateCount = 0;
  lines.forEach((raw, idx) => {
    const s = raw.trim();
    if (!s) return;
    if (!/^https?:\/\/\S+$/i.test(s)) {
      invalidLines.push({ line: idx + 1, text: s });
      return;
    }
    if (seen.has(s)) {
      duplicateCount += 1;
      if (!duplicates.includes(s)) duplicates.push(s);
      return;
    }
    seen.add(s);
    urls.push(s);
  });
  return { urls, invalidLines, duplicateCount, duplicates };
}

export function validateConcurrency(raw: string | number, min: number, max: number): { ok: boolean; value: number; error: string } {
  const n = typeof raw === 'number' ? raw : Number(String(raw).trim());
  if (raw === '' || raw === null || !Number.isInteger(n) || n < min || n > max) {
    return { ok: false, value: min, error: `请输入 ${min}–${max} 之间的整数` };
  }
  return { ok: true, value: n, error: '' };
}
