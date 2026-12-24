import type { EnqueueUploadResult, FileItem, TransferSettings, TransferTask } from '../types/api';
import { invokeCmd } from './client';

export const transfersApi = {
  enqueueUpload: (localPaths: string[], remoteDir: string) =>
    invokeCmd<EnqueueUploadResult>('enqueue_upload', { localPaths, remoteDir }),
  enqueueDownloadBridge: (items: FileItem[], localDir: string, singleFileSavePath?: string | null) =>
    invokeCmd<string[]>('enqueue_download', { items, localDir, singleFileSavePath: singleFileSavePath || null }),
  pauseTransfer: (taskId: string) => invokeCmd<void>('pause_transfer', { taskId }),
  resumeTransfer: (taskId: string) => invokeCmd<void>('resume_transfer', { taskId }),
  cancelTransfer: (taskId: string) => invokeCmd<void>('cancel_transfer', { taskId }),
  retryTransfer: (taskId: string) => invokeCmd<void>('retry_transfer', { taskId }),
  clearCompletedTransfers: () => invokeCmd<void>('clear_completed_transfers'),
  listTransfers: () => invokeCmd<TransferTask[]>('list_transfers'),
  getTransferSettings: () => invokeCmd<TransferSettings>('get_transfer_settings'),
  setTransferSettings: (settings: TransferSettings) =>
    invokeCmd<TransferSettings>('set_transfer_settings', { settings }),
};
