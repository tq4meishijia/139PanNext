import type {
  BatchOpResult,
  FileItem,
  ListDirRequest,
  ListDirResult,
  StorageDomain,
} from '../types/api';
import { invokeCmd } from './client';

export const cloudApi = {
  listDir: (req: ListDirRequest) => invokeCmd<ListDirResult>('list_dir', req as Record<string, unknown>),
  createFolder: (parentPath: string, name: string) =>
    invokeCmd<void>('create_folder', { parentPath, name }),
  renameItem: (path: string, newName: string) =>
    invokeCmd<void>('rename_item', { path, newName }),
  moveItems: (srcPaths: string[], dstDir: string, copy: boolean) =>
    invokeCmd<BatchOpResult>('move_items', { srcPaths, dstDir, copy }),
  removeItems: (paths: string[]) =>
    invokeCmd<BatchOpResult>('remove_items', { paths }),
  getDownloadUrl: (item: FileItem, domain?: StorageDomain | null) =>
    invokeCmd<string>('get_download_url', { item, domain: domain || null }),
  getDownloadUrlByPath: (remotePath: string) =>
    invokeCmd<string>('get_download_url', { remotePath }),
  shareList: (linkId: string, password?: string | null, nodeId?: string | null) =>
    invokeCmd<FileItem[]>('share_list', { linkId, password: password || null, nodeId: nodeId || null }),
  shareDownloadUrl: (linkId: string, password: string | null | undefined, coId: string) =>
    invokeCmd<string>('share_download_url', { linkId, password: password || '', coId }),
  openLocalPath: (path: string) => invokeCmd<void>('open_local_path', { path }),
};
