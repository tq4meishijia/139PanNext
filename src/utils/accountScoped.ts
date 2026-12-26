import { onAuthAccountChanged, useAuthStore } from '../stores/auth';
import { useFavoritesStore } from '../stores/favorites';
import { useFilesStore } from '../stores/files';
import { usePreviewStore } from '../stores/preview';
import { useRecycleStore } from '../stores/recycle';
import { useSearchStore } from '../stores/search';
import { useUiStore } from '../stores/ui';

/**
 * F07：账号切换/退出/移除当前账号后，丢弃所有只属于「上一个账号」的内存视图状态。
 * 文件列表、搜索、预览、回收站、收藏筛选都是按当前授权账号加载的；
 * 不清理会让 A 账号的缓存/预览/回收站数据出现在 B 账号的界面上。
 * 下载/上传任务列表不在此清理：后端只在没有活动任务时允许切换，历史记录有 accountKey 归属。
 */
export function resetAccountViews(): void {
  useFilesStore().resetAfterLogout();
  useSearchStore().close();
  usePreviewStore().close();
  useRecycleStore().reset();
  useFavoritesStore().resetFavorites();
  useUiStore().closeContextMenu();
}

/**
 * 账号变更后重建当前账号的视图：先清空上一账号状态，再在仍处于登录态时重新加载根目录。
 * 退出/移除最后一个账号后不加载任何内容。
 */
export async function reloadAccountViews(): Promise<void> {
  resetAccountViews();
  const auth = useAuthStore();
  if (auth.loggedIn.value) {
    await useFilesStore().refresh();
  }
}

let registered = false;

/** 在 App 启动时注册一次：任何账号上下文变化（登录另一个账号/切换/移除/退出）都自动重建视图。 */
export function registerAccountViewSync(): void {
  if (registered) return;
  registered = true;
  onAuthAccountChanged(reloadAccountViews);
}
