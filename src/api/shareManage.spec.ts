import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { CreatedShare, RevokeSharesResult, SharePage } from '../types/shareManage';

vi.mock('./client', () => ({ invokeCmd: vi.fn() }));

import { invokeCmd } from './client';
import { shareManageApi } from './shareManage';
import { SHARE_PAGE_SIZE } from '../utils/shareManage';

// 仅断言 IPC 命令名与参数形状；返回值均为合成数据。
describe('shareManageApi IPC 封装', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it('create 调用 create_share，透传 itemIds / expires / password（不额外发送前端状态）', async () => {
    const created: CreatedShare = {
      linkId: 'new-link',
      linkUrl: 'https://example.invalid/s/NEW',
      passwd: 'DEMO1',
      objId: 'obj-new',
      autoFillPasswdLink: '',
    };
    vi.mocked(invokeCmd).mockResolvedValue(created);
    const res = await shareManageApi.create({
      itemIds: ['item-a', 'item-b'],
      expires: '7d',
      password: 'auto',
    });
    expect(res).toBe(created);
    expect(invokeCmd).toHaveBeenCalledTimes(1);
    expect(invokeCmd).toHaveBeenCalledWith('create_share', {
      itemIds: ['item-a', 'item-b'],
      expires: '7d',
      password: 'auto',
    });
  });

  it.each([
    ['1d', 'none'],
    ['permanent', 'auto'],
  ] as const)('create 透传枚举 expires=%s password=%s', async (expires, password) => {
    vi.mocked(invokeCmd).mockResolvedValue({
      linkId: 'l',
      linkUrl: 'https://example.invalid/s/L',
      passwd: '',
      objId: '',
      autoFillPasswdLink: '',
    });
    await shareManageApi.create({ itemIds: ['x'], expires, password });
    expect(invokeCmd).toHaveBeenCalledWith('create_share', {
      itemIds: ['x'],
      expires,
      password,
    });
  });

  it('list 调用 list_my_shares：qryType=1/2、page 从 1 开始、默认 pageSize=20', async () => {
    const page: SharePage = { qryType: 1, page: 1, pageSize: SHARE_PAGE_SIZE, total: 0, hasMore: false, items: [] };
    vi.mocked(invokeCmd).mockResolvedValue(page);
    const res = await shareManageApi.list(1, 1);
    expect(res).toBe(page);
    expect(invokeCmd).toHaveBeenCalledWith('list_my_shares', {
      qryType: 1,
      page: 1,
      pageSize: SHARE_PAGE_SIZE,
    });
    expect(SHARE_PAGE_SIZE).toBe(20);
  });

  it('list 收到分享（qryType=2）与自定义分页参数', async () => {
    vi.mocked(invokeCmd).mockResolvedValue({ qryType: 2, page: 3, pageSize: 50, total: 0, hasMore: false, items: [] });
    await shareManageApi.list(2, 3, 50);
    expect(invokeCmd).toHaveBeenCalledWith('list_my_shares', {
      qryType: 2,
      page: 3,
      pageSize: 50,
    });
  });

  it('revoke 调用 revoke_shares 并原样透传 linkIds（批量）', async () => {
    const result: RevokeSharesResult = { total: 2, succeeded: 1, failed: [{ linkId: 'b', error: 'ERR_API:失败' }], allSucceeded: false };
    vi.mocked(invokeCmd).mockResolvedValue(result);
    const res = await shareManageApi.revoke(['a', 'b']);
    expect(res).toBe(result);
    expect(invokeCmd).toHaveBeenCalledTimes(1);
    expect(invokeCmd).toHaveBeenCalledWith('revoke_shares', { linkIds: ['a', 'b'] });
  });

  it('IPC 失败时原样抛出（由 store 统一解析为错误文案）', async () => {
    vi.mocked(invokeCmd).mockRejectedValue('ERR_API:服务端返回未成功');
    await expect(shareManageApi.list(1, 1)).rejects.toBe('ERR_API:服务端返回未成功');
  });
});
