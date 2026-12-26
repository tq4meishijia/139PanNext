import type { RecycleListResult, RecycleTaskResult } from '../types/api';
import { invokeCmd } from './client';

/** 回收站单页大小上限（与 Rust 端 RECYCLE_PAGE_SIZE_MAX 一致）。 */
export const RECYCLE_PAGE_SIZE = 100;

export const recycleApi = {
  /** 分页列出回收站条目；不传 cursor 取第一页。 */
  list: (req: { cursor?: string | null; pageSize?: number } = {}) =>
    invokeCmd<RecycleListResult>('recycle_list', {
      cursor: req.cursor || null,
      pageSize: req.pageSize ?? RECYCLE_PAGE_SIZE,
    }),
  /** 还原条目到原位置（服务端异步任务，命令返回时任务已终态）。 */
  restore: (fileIds: string[]) => invokeCmd<RecycleTaskResult>('recycle_restore', { fileIds }),
  /** 永久删除（不可恢复）；服务端异步任务。 */
  deleteForever: (fileIds: string[]) =>
    invokeCmd<RecycleTaskResult>('recycle_delete_forever', { fileIds }),
  /** 清空回收站（不可恢复，危险操作需二次确认）；服务端异步任务。 */
  clear: () => invokeCmd<RecycleTaskResult>('recycle_clear'),
};
