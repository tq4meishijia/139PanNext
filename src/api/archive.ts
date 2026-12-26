import type { AddDownloadsResult, FileItem } from '../types/api';
import { invokeCmd } from './client';

/**
 * F03 文件夹打包下载（personal_new）。
 *
 * 后端命令：
 * - add_archive_downloads：调用 139 `/file/archiveFiles` 生成 ZIP（或拿到 taskId 后轮询 `/task/get`），
 *   拿到 ZIP 直链后交给既有 aria2 队列；返回入队结果。耗时较长（服务端打包需数秒到数分钟），
 *   期间通过 requestId 标记这次打包，可调用 cancel_archive_download 取消等待。
 * - cancel_archive_download：请求取消某次仍在打包/轮询中的任务；任务已完成入队时返回 false。
 */
export const archiveApi = {
  addArchiveDownloads: (items: FileItem[], dir: string | null, requestId: string) =>
    invokeCmd<AddDownloadsResult>('add_archive_downloads', { items, dir: dir || null, requestId }),
  cancelArchiveDownload: (requestId: string) =>
    invokeCmd<boolean>('cancel_archive_download', { requestId }),
};
