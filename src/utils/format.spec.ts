import { describe, expect, it } from 'vitest';
import { fmtBytesPair, fmtSize, fmtSpeed, fmtTime, splitFileName } from './format';

describe('format utils', () => {
  it('fmtSize 字节与常用单位格式化', () => {
    expect(fmtSize(0)).toBe('0 B');
    expect(fmtSize(512)).toBe('512 B');
    expect(fmtSize(1024)).toBe('1.0 KB');
    expect(fmtSize(2.4 * 1024 * 1024)).toBe('2.4 MB');
    expect(fmtSize(1024 ** 3)).toBe('1.0 GB');
    expect(fmtSize(-1)).toBe('—');
    expect(fmtSize(null)).toBe('—');
  });

  it('fmtSpeed 速度显示与空闲占位', () => {
    expect(fmtSpeed(1024)).toBe('1.0 KB/s');
    expect(fmtSpeed(0)).toBe('—');
    expect(fmtSpeed(null)).toBe('—');
  });

  it('fmtTime 格式化与空值兜底', () => {
    expect(fmtTime('')).toBe('—');
    expect(fmtTime('2026-12-24T08:05:09.000Z')).toMatch(/^2026-12-24 /);
    expect(fmtTime('not-a-date')).toBe('not-a-date');
  });

  it('fmtBytesPair 未拿到总大小时显示未知大小', () => {
    expect(fmtBytesPair(1024, 2048)).toBe('1.0 KB / 2.0 KB');
    expect(fmtBytesPair(1024, 0)).toBe('1.0 KB / 未知大小');
  });

  it('splitFileName 长名切分保留尾部扩展名', () => {
    expect(splitFileName('短.txt')).toEqual({ head: '短.txt', tail: '' });
    const long = '2026年度工作总结汇报_最终修订版（第12稿）.docx';
    const parts = splitFileName(long);
    expect(parts.tail.endsWith('.docx')).toBe(true);
    expect(parts.head + parts.tail).toBe(long);
    expect(parts.tail.length).toBeGreaterThanOrEqual(8);
  });
});
