import type {
  AddDownloadsResult,
  DownloadDirValidation,
  DownloadEngineStatus,
  DownloadTask,
  FileItem,
  TransferSettings,
} from '../types/api';
import { invokeCmd } from './client';

export const downloadsApi = {
  listDownloads: () => invokeCmd<DownloadTask[]>('list_downloads'),
  addCloudDownloads: (items: FileItem[], dir?: string | null) =>
    invokeCmd<AddDownloadsResult>('add_cloud_downloads', { items, dir: dir || null }),
  addUrlDownloads: (urls: string[], dir?: string | null) =>
    invokeCmd<AddDownloadsResult>('add_url_downloads', { urls, dir: dir || null }),
  pauseDownload: (gid: string) => invokeCmd<void>('pause_download', { gid }),
  resumeDownload: (gid: string) => invokeCmd<void>('resume_download', { gid }),
  removeDownload: (gid: string) =>
    invokeCmd<void>('remove_download', { gid, deleteFiles: false }),
  retryDownload: (gid: string) => invokeCmd<string>('retry_download', { gid }),
  pauseAllDownloads: () => invokeCmd<void>('pause_all_downloads'),
  resumeAllDownloads: () => invokeCmd<void>('resume_all_downloads'),
  restartAria2Engine: () => invokeCmd<DownloadEngineStatus>('restart_aria2_engine'),
  getDownloadEngineStatus: () => invokeCmd<DownloadEngineStatus>('get_download_engine_status'),
  getDownloadDir: () => invokeCmd<string>('get_download_dir'),
  validateDownloadDir: (path: string) =>
    invokeCmd<DownloadDirValidation>('validate_download_dir', { path }),
  setDownloadDir: (path: string) =>
    invokeCmd<TransferSettings>('set_download_dir', { path }),
};
