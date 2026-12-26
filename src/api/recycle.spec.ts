import { beforeEach, describe, expect, it, vi } from 'vitest';
import { recycleApi, RECYCLE_PAGE_SIZE } from './recycle';

const invokeCmd = vi.hoisted(() => vi.fn());
vi.mock('./client', () => ({ invokeCmd: (...args: unknown[]) => invokeCmd(...args) }));

const taskResult = { taskId: 't-1', status: 'Succeed', taskType: 'recycle', failures: [] };

describe('recycleApi', () => {
  beforeEach(() => {
    invokeCmd.mockReset();
    invokeCmd.mockResolvedValue(taskResult);
  });

  it('list 默认拉取首页：cursor=null、pageSize=100', async () => {
    invokeCmd.mockResolvedValueOnce({ items: [], nextCursor: null });
    const res = await recycleApi.list();
    expect(RECYCLE_PAGE_SIZE).toBe(100);
    expect(invokeCmd).toHaveBeenCalledWith('recycle_list', { cursor: null, pageSize: 100 });
    expect(res).toEqual({ items: [], nextCursor: null });
  });

  it('list 透传续页 cursor 与自定义 pageSize，空 cursor 归一为 null', async () => {
    await recycleApi.list({ cursor: 'cursor-2', pageSize: 50 });
    expect(invokeCmd).toHaveBeenLastCalledWith('recycle_list', { cursor: 'cursor-2', pageSize: 50 });
    await recycleApi.list({ cursor: '', pageSize: 20 });
    expect(invokeCmd).toHaveBeenLastCalledWith('recycle_list', { cursor: null, pageSize: 20 });
  });

  it('restore 调用 recycle_restore 并携带 fileIds', async () => {
    const res = await recycleApi.restore(['f1', 'f2']);
    expect(invokeCmd).toHaveBeenCalledWith('recycle_restore', { fileIds: ['f1', 'f2'] });
    expect(res).toBe(taskResult);
  });

  it('deleteForever 调用 recycle_delete_forever 并携带 fileIds', async () => {
    await recycleApi.deleteForever(['f9']);
    expect(invokeCmd).toHaveBeenCalledWith('recycle_delete_forever', { fileIds: ['f9'] });
  });

  it('clear 调用 recycle_clear（无参数）', async () => {
    await recycleApi.clear();
    expect(invokeCmd).toHaveBeenCalledWith('recycle_clear');
  });

  it('后端 ERR_* 错误原样透传给调用方（不吞错、不假成功）', async () => {
    invokeCmd.mockRejectedValueOnce('ERR_API:回收站任务失败：文件已被删除');
    await expect(recycleApi.restore(['f1'])).rejects.toBe('ERR_API:回收站任务失败：文件已被删除');
    invokeCmd.mockRejectedValueOnce('ERR_AUTH:当前未登录，请先登录后再查看回收站');
    await expect(recycleApi.list()).rejects.toBe('ERR_AUTH:当前未登录，请先登录后再查看回收站');
    invokeCmd.mockRejectedValueOnce('ERR_NETWORK:网络不可用');
    await expect(recycleApi.clear()).rejects.toBe('ERR_NETWORK:网络不可用');
  });
});
