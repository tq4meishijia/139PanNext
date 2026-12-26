import { describe, expect, it } from 'vitest';
import {
  composeShareCopyText,
  formatShareDate,
  shareDisplayName,
  shareExpiryText,
  shareRangeText,
  shareStatus,
} from './shareManage';

// 仅使用合成数据（example.invalid / 假提取码），不含任何真实链接或凭据。
describe('shareManage utils', () => {
  it('formatShareDate 本地时间格式化与无效值兜底', () => {
    const ms = new Date(2026, 11, 26, 9, 5).getTime();
    expect(formatShareDate(ms)).toBe('2026-12-26 09:05');
    expect(formatShareDate(0)).toBe('—');
    expect(formatShareDate(-1)).toBe('—');
    expect(formatShareDate(Number.NaN)).toBe('—');
  });

  it('shareStatus：未到期且服务端有效 → 有效', () => {
    const now = new Date(2026, 11, 26, 10, 0).getTime();
    const future = now + 60_000;
    expect(shareStatus({ status: 'active', isInvalid: false, expireTime: future }, now)).toEqual({
      key: 'active',
      label: '有效',
    });
    expect(shareStatus({ status: 'active', isInvalid: false, expireTime: 0 }, now).key).toBe('active');
  });

  it('shareStatus：到期（含边界）或服务端标记失效 → 已过期 / 已失效', () => {
    const now = new Date(2026, 11, 26, 10, 0).getTime();
    expect(shareStatus({ status: 'active', isInvalid: false, expireTime: now }, now)).toEqual({
      key: 'expired',
      label: '已过期',
    });
    expect(shareStatus({ status: 'active', isInvalid: false, expireTime: now - 1 }, now).key).toBe('expired');
    // 客户端依据 expireTime 兜底判定过期（服务端仍报 active）
    expect(shareStatus({ status: 'active', isInvalid: false, expireTime: now - 5 }, now).label).toBe('已过期');
    // 服务端失效但未到期 → 已失效（非时间过期）
    expect(shareStatus({ status: 'active', isInvalid: true, expireTime: now + 60_000 }, now)).toEqual({
      key: 'invalid',
      label: '已失效',
    });
    expect(shareStatus({ status: 'expired', isInvalid: false, expireTime: 0 }, now)).toEqual({
      key: 'invalid',
      label: '已失效',
    });
    // 服务端失效且已到期 → 已过期
    expect(shareStatus({ status: 'expired', isInvalid: true, expireTime: now - 1 }, now).label).toBe('已过期');
  });

  it('shareExpiryText：永久与到期时间', () => {
    expect(shareExpiryText({ expireTime: 0 })).toBe('永久有效');
    expect(shareExpiryText({ expireTime: -100 })).toBe('永久有效');
    expect(shareExpiryText({ expireTime: Number.NaN })).toBe('永久有效');
    const ms = new Date(2027, 0, 2, 3, 4).getTime();
    expect(shareExpiryText({ expireTime: ms })).toBe('有效期至 2027-01-02 03:04');
  });

  it('shareDisplayName：空名称回退为未命名分享', () => {
    expect(shareDisplayName({ name: '  资料合集  ' })).toBe('资料合集');
    expect(shareDisplayName({ name: '' })).toBe('未命名分享');
    expect(shareDisplayName({ name: '   ' })).toBe('未命名分享');
  });

  it('composeShareCopyText：链接 / 提取码 / 链接及提取码', () => {
    const url = 'https://example.invalid/s/DEMO-URL-1';
    const pwd = 'DEMO1';
    expect(composeShareCopyText(url, pwd, 'url')).toBe(url);
    expect(composeShareCopyText(url, pwd, 'code')).toBe(pwd);
    expect(composeShareCopyText(url, pwd, 'both')).toBe(`链接：${url} 提取码：${pwd}`);
    // 无提取码：both 仅复制链接
    expect(composeShareCopyText(url, '', 'both')).toBe(url);
    expect(composeShareCopyText(` ${url} `, '', 'url')).toBe(url);
    // 提取码缺失时复制提取码返回空串（由调用方提示，不写剪贴板）
    expect(composeShareCopyText(url, '   ', 'code')).toBe('');
    expect(composeShareCopyText('', pwd, 'both')).toBe(`提取码：${pwd}`);
    expect(composeShareCopyText('', '', 'both')).toBe('');
  });

  it('shareRangeText：已显示条数与服务端总数', () => {
    expect(shareRangeText(0, 0)).toBe('已显示 0 条');
    expect(shareRangeText(2, 5)).toBe('已显示 2 条，共 5 条');
    expect(shareRangeText(5, 5)).toBe('已显示 5 条');
    // 服务端总数小于已加载数时不倒挂
    expect(shareRangeText(5, 3)).toBe('已显示 5 条');
    expect(shareRangeText(3, Number.NaN)).toBe('已显示 3 条');
  });
});
