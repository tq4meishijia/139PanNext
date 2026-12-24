import { describe, expect, it } from 'vitest';
import {
  downloadErrorText,
  downloadStatusMeta,
  parseUrlInput,
  progressPercent,
  transferStatusMeta,
  validateConcurrency,
} from './downloadMeta';
import type { DownloadStatus, TransferStatus } from '../types/api';

describe('downloadMeta', () => {
  it('六种 aria2 下载状态映射中文标签与语义色 token', () => {
    const labels: Record<DownloadStatus, string> = {
      active: '下载中',
      waiting: '排队中',
      paused: '已暂停',
      complete: '已完成',
      error: '出错',
      removed: '已移除',
    };
    for (const [k, label] of Object.entries(labels)) {
      const m = downloadStatusMeta(k as DownloadStatus);
      expect(m.label).toBe(label);
      expect(m.bg.startsWith('var(--')).toBe(true);
      expect(m.ink.startsWith('var(--')).toBe(true);
    }
  });

  it('六种上传状态映射完整', () => {
    const labels: Record<TransferStatus, string> = {
      queued: '排队中',
      running: '上传中',
      paused: '已暂停',
      completed: '已完成',
      failed: '失败',
      canceled: '已取消',
    };
    for (const [k, label] of Object.entries(labels)) {
      expect(transferStatusMeta(k as TransferStatus).label).toBe(label);
    }
  });

  it('进度百分比四舍五入并钳制在 0..100', () => {
    expect(progressPercent(0.314)).toBe(31);
    expect(progressPercent(0.315)).toBe(32);
    expect(progressPercent(1.4)).toBe(100);
    expect(progressPercent(-0.2)).toBe(0);
    expect(progressPercent(undefined)).toBe(0);
    expect(progressPercent(Number.NaN)).toBe(0);
  });

  it('aria2 错误码中文映射与自定义错误优先', () => {
    expect(downloadErrorText('22', null)).toContain('403');
    expect(downloadErrorText('9')).toContain('磁盘');
    expect(downloadErrorText('1')).toBe('网络连接超时');
    expect(downloadErrorText('1', '自定义中文原因')).toBe('自定义中文原因');
    expect(downloadErrorText('99', null)).toContain('99');
    expect(downloadErrorText(null, null)).toContain('点击重试');
  });

  it('URL 分行解析：过滤非法行、记录行号、按原始顺序去重', () => {
    const text = [
      'https://a.com/1.zip',
      '',
      'ftp://bad.com/x',
      '  https://a.com/1.zip  ',
      'javascript:alert(1)',
      'http://b.com/2.mkv',
    ].join('\r\n');
    const r = parseUrlInput(text);
    expect(r.urls).toEqual(['https://a.com/1.zip', 'http://b.com/2.mkv']);
    expect(r.invalidLines.map((x) => x.line)).toEqual([3, 5]);
    expect(r.invalidLines[0].text).toBe('ftp://bad.com/x');
    expect(r.duplicateCount).toBe(1);
    expect(r.duplicates).toEqual(['https://a.com/1.zip']);
  });

  it('URL 解析拒绝裸域名与空输入', () => {
    expect(parseUrlInput('').urls).toEqual([]);
    expect(parseUrlInput('example.com/a.zip').invalidLines.length).toBe(1);
  });

  it('并发数校验：整数边界与非法输入', () => {
    expect(validateConcurrency('4', 1, 32)).toEqual({ ok: true, value: 4, error: '' });
    expect(validateConcurrency(32, 1, 32).ok).toBe(true);
    expect(validateConcurrency('33', 1, 32).ok).toBe(false);
    expect(validateConcurrency('0', 1, 32).ok).toBe(false);
    expect(validateConcurrency('2.5', 1, 16).ok).toBe(false);
    expect(validateConcurrency('', 1, 16).ok).toBe(false);
    expect(validateConcurrency(17, 1, 16).ok).toBe(false);
  });
});
