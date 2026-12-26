import type { StorageDomain } from '../types/api';
import { invokeCmd } from './client';

/** F13 本机收藏 / 标签的数据形状（与 Rust `features::favorites_store` 的 serde camelCase 输出一致）。 */
export interface TagDef {
  id: string;
  name: string;
  createdAt: number;
}

export interface FavoriteEntry {
  fileId: string;
  name: string;
  isDir: boolean;
  /** 收藏时所在目录的远端路径，仅作展示/跳转提示 */
  dirPath: string;
  favoritedAt: number;
}

export interface FavoritesBucket {
  /** fileId -> 收藏条目 */
  favorites: Record<string, FavoriteEntry>;
  /** 标签定义（id 稳定，重命名不换 id） */
  tags: TagDef[];
  /** fileId -> 有序标签 id 列表 */
  fileTags: Record<string, string[]>;
  updatedAt: number;
}

export interface FavoritesScope {
  domain: StorageDomain | string;
  cloudId?: string | null;
}

export interface SetStarRequest {
  fileId: string;
  name: string;
  isDir: boolean;
  dirPath?: string;
  starred: boolean;
}

export function emptyFavoritesBucket(): FavoritesBucket {
  return { favorites: {}, tags: [], fileTags: {}, updatedAt: 0 };
}

/**
 * 把命令返回的桶快照规整为完整形状（缺省字段补空），防止旧版本/异常响应让 UI 读 undefined。
 */
export function normalizeFavoritesBucket(raw: Partial<FavoritesBucket> | null | undefined): FavoritesBucket {
  return {
    favorites: raw && raw.favorites && typeof raw.favorites === 'object' ? raw.favorites : {},
    tags: raw && Array.isArray(raw.tags) ? raw.tags : [],
    fileTags: raw && raw.fileTags && typeof raw.fileTags === 'object' ? raw.fileTags : {},
    updatedAt: raw && typeof raw.updatedAt === 'number' ? raw.updatedAt : 0,
  };
}

/**
 * F13 全部是**本机**命令：只读写应用数据目录下的 favorites.json，不调用任何云盘写接口、不跨设备同步。
 * 账号由后端从当前登录态推导（`AppState::status().account`），前端只传存储域与 cloudId 作为分桶维度。
 * `share` 域会被后端以 ERR_FAVORITES_DOMAIN 拒绝。
 */
export const favoritesApi = {
  get: (scope: FavoritesScope) =>
    invokeCmd<FavoritesBucket>('favorites_get', {
      domain: scope.domain,
      cloudId: scope.cloudId || null,
    }),
  setStar: (scope: FavoritesScope, req: SetStarRequest) =>
    invokeCmd<FavoritesBucket>('favorites_set_star', {
      fileId: req.fileId,
      name: req.name,
      isDir: req.isDir,
      dirPath: req.dirPath || '',
      starred: req.starred,
      domain: scope.domain,
      cloudId: scope.cloudId || null,
    }),
  createTag: (scope: FavoritesScope, name: string) =>
    invokeCmd<FavoritesBucket>('favorites_create_tag', {
      name,
      domain: scope.domain,
      cloudId: scope.cloudId || null,
    }),
  renameTag: (scope: FavoritesScope, tagId: string, name: string) =>
    invokeCmd<FavoritesBucket>('favorites_rename_tag', {
      tagId,
      name,
      domain: scope.domain,
      cloudId: scope.cloudId || null,
    }),
  deleteTag: (scope: FavoritesScope, tagId: string) =>
    invokeCmd<FavoritesBucket>('favorites_delete_tag', {
      tagId,
      domain: scope.domain,
      cloudId: scope.cloudId || null,
    }),
  setFileTags: (scope: FavoritesScope, fileId: string, tagIds: string[]) =>
    invokeCmd<FavoritesBucket>('favorites_set_file_tags', {
      fileId,
      tagIds,
      domain: scope.domain,
      cloudId: scope.cloudId || null,
    }),
};
