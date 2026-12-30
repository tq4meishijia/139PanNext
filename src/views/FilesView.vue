<script setup lang="ts">
import { computed, onBeforeUnmount } from 'vue';
import { Link2, RefreshCw, Star } from '@lucide/vue';
import { useFilesStore } from '../stores/files';
import { useFavoritesStore } from '../stores/favorites';
import { useUiStore } from '../stores/ui';
import { useAuthStore } from '../stores/auth';
import { useSearchStore } from '../stores/search';
import type { SearchFileItem } from '../types/api';
import { filterItems, sortItems } from '../utils/fileOps';
import { pickUploadFiles } from '../api/client';
import BreadcrumbBar from '../components/file/BreadcrumbBar.vue';
import ShareLinkBar from '../components/file/ShareLinkBar.vue';
import FavoritesFilterBar from '../components/file/FavoritesFilterBar.vue';
import BatchActionBar from '../components/file/BatchActionBar.vue';
import ArchiveProgressBanner from '../components/file/ArchiveProgressBanner.vue';
import FileTable from '../components/file/FileTable.vue';
import FileGrid from '../components/file/FileGrid.vue';
import StatePlaceholder from '../components/common/StatePlaceholder.vue';
import SearchResultsPanel from '../components/file/SearchResultsPanel.vue';

const files = useFilesStore();
const ui = useUiStore();
const auth = useAuthStore();
const search = useSearchStore();

/** F05：关闭全盘搜索面板，回到原目录视图（目录筛选/排序/导航状态原样保留）。 */
function handleCloseSearch() {
  search.close();
  files.state.searchQuery = '';
}

/**
 * F05：点击搜索结果——先收起面板，再由 files store 导航：
 * 文件夹以 fileId 打开该目录；文件定位到所在目录（不改排序，历史栈保留原位置可后退）。
 */
function handleOpenSearchResult(item: SearchFileItem) {
  handleCloseSearch();
  void files.openSearchResult(item).catch(() => {
    ui.pushToast({ type: 'error', message: '打开目录失败，请稍后重试' });
  });
}

// 离开文件视图（切到下载/上传等）时收起面板并丢弃在途搜索，回来不残留旧结果。
onBeforeUnmount(() => {
  if (search.state.active) handleCloseSearch();
});

const shareSortedItems = computed(() =>
  sortItems(filterItems(files.state.share.items, files.state.searchQuery), {
    key: files.state.sortKey,
    dir: files.state.sortDir,
  }),
);

const listLoading = computed(() =>
  files.isShareView.value ? files.state.share.loading : files.state.loading,
);
const listItems = computed(() => (files.isShareView.value ? shareSortedItems.value : files.visibleItems.value));
const selectedVisibleCount = computed(
  () => listItems.value.filter((i) => files.state.selectedIds.includes(i.id)).length,
);
const isUnauthFileView = computed(() => !files.isShareView.value && !auth.loggedIn.value);

const errorKind = computed(() => {
  const err = files.state.error;
  if (!err) return 'error';
  if (err.code === 'ERR_AUTH' || err.code === 'ERR_AUTH_EXPIRED' || err.code === 'ERR_AUTH_COOKIE') return 'expired';
  if (/权限|无权|denied|forbidden/i.test(err.message)) return 'forbidden';
  return 'error';
});

const showEmptyDir = computed(() => {
  if (files.isShareView.value) return false;
  return !isUnauthFileView.value && !files.state.loading && !files.state.error && files.state.items.length === 0 && files.state.hasLoaded;
});

const showSearchEmpty = computed(
  () =>
    !listLoading.value &&
    listItems.value.length === 0 &&
    files.state.searchQuery.trim().length > 0 &&
    (files.isShareView.value ? files.state.share.items.length > 0 : files.state.items.length > 0) &&
    !files.state.share.error,
);

const showShareList = computed(() => listItems.value.length > 0 || listLoading.value);

const favorites = useFavoritesStore();
const favoritesFilterActive = computed(() => !files.isShareView.value && favorites.filterActive.value);
const showFavoritesEmpty = computed(
  () =>
    favoritesFilterActive.value &&
    !listLoading.value &&
    listItems.value.length === 0 &&
    files.state.items.length > 0 &&
    !files.state.error &&
    files.state.searchQuery.trim().length === 0,
);

function focusShareInput() {
  const el = document.querySelector<HTMLInputElement>('[data-testid="share-link-input"]');
  el?.focus();
  el?.select();
}

async function legacyImportFromEmpty() {
  const ok = await auth.importLegacy();
  if (ok) {
    ui.pushToast({ type: 'success', message: '已从旧版配置导入并登录成功' });
    await files.refresh();
  } else {
    ui.pushToast({ type: 'error', message: auth.state.loginError || '导入旧版配置失败' });
  }
}

async function uploadFromEmpty() {
  if (!files.canWrite.value) return;
  try {
    const paths = await pickUploadFiles();
    if (paths.length) await files.enqueueUploadPaths(paths);
  } catch {
    ui.pushToast({ type: 'error', message: '无法打开文件选择器' });
  }
}
</script>

<template>
  <div class="files-view">
    <div class="workbar">
      <BreadcrumbBar />
      <span v-if="files.state.searchQuery.trim() || favoritesFilterActive" class="filter-count" data-testid="filter-count">
        筛选出 {{ listItems.length }} 项
        <template v-if="favoritesFilterActive">（本机筛选，仅当前已加载的 {{ files.state.items.length }} 项）</template>
      </span>
      <button
        type="button"
        class="icon-btn"
        data-testid="refresh-btn"
        title="刷新当前目录 (F5)"
        aria-label="刷新当前目录"
        :disabled="files.state.loading"
        @click="files.refresh()"
      >
        <RefreshCw :size="16" :stroke-width="1.75" :class="{ spin: files.state.loading }" />
      </button>
    </div>

    <ShareLinkBar v-if="files.isShareView.value" />
    <FavoritesFilterBar v-if="!files.isShareView.value" />

    <div class="content-area">
      <BatchActionBar v-if="selectedVisibleCount > 0 && listItems.length > 0" />
      <ArchiveProgressBanner />

      <SearchResultsPanel
        v-if="search.state.active"
        @open="handleOpenSearchResult"
        @close="handleCloseSearch"
      />

      <div v-if="files.state.error && files.state.items.length && !files.isShareView.value" class="refresh-err-bar">
        <span>刷新失败（已保留原列表）：{{ files.state.error.message }}</span>
        <button type="button" class="btn btn-sm btn-ghost" @click="files.refresh()">重新加载</button>
      </div>

      <template v-if="files.isShareView.value">
        <template v-if="showShareList">
          <FileTable v-if="ui.state.viewMode === 'list' || listLoading" :items="listItems" :loading="listLoading" />
          <FileGrid v-else :items="listItems" />
        </template>
        <div v-else class="placeholder-overlay">
          <div v-if="!files.state.share.submitted && !files.state.share.items.length && !files.state.share.error" class="clean-empty">
            <Link2 :size="32" :stroke-width="1.75" class="clean-icon" />
            <div class="clean-title">{{ files.state.share.hint || '请输入分享链接后点击「打开分享」' }}</div>
            <div class="muted-text">支持粘贴分享链接、link_id 或 link_id#提取码；也可在上方提取码框单独填写</div>
          </div>
          <StatePlaceholder
            v-else-if="files.state.share.error"
            kind="share-error"
            title="分享链接无法打开"
            :description="`加载失败：${files.state.share.error}`"
            primary-text="重新输入"
            @primary="focusShareInput"
          />
          <StatePlaceholder v-else-if="showSearchEmpty" kind="search-empty" :keyword="files.state.searchQuery" :total-count="files.state.share.items.length" primary-text="清空搜索" @primary="files.state.searchQuery = ''" />
          <StatePlaceholder v-else kind="share-empty" />
        </div>
      </template>

      <template v-else>
        <StatePlaceholder
          v-if="isUnauthFileView"
          kind="unauth"
          title="尚未登录中国移动云盘"
          description="支持内嵌官方窗口扫码登录、Authorization 导入等方式；凭据经 DPAPI 加密保存在本机"
          primary-text="登录账号"
          secondary-text="导入旧版登录态"
          @primary="auth.openLoginDialog()"
          @secondary="legacyImportFromEmpty"
        />
        <StatePlaceholder
          v-else-if="files.state.error && !files.state.items.length"
          :kind="errorKind"
          title="文件列表加载失败"
          :description="files.state.error.message"
          :primary-text="errorKind === 'expired' ? '重新登录' : '重新加载'"
          @primary="errorKind === 'expired' ? auth.openLoginDialog() : files.refresh()"
        />
        <StatePlaceholder
          v-else-if="showEmptyDir"
          kind="empty"
          :primary-text="files.canWrite.value ? '上传文件' : '刷新'"
          :secondary-text="files.canWrite.value ? '新建文件夹' : undefined"
          @primary="files.canWrite.value ? uploadFromEmpty() : files.refresh()"
          @secondary="files.openMkdir()"
        />
        <StatePlaceholder v-else-if="showSearchEmpty" kind="search-empty" :keyword="files.state.searchQuery" :total-count="files.state.items.length" primary-text="清空搜索" @primary="files.state.searchQuery = ''" />
        <div v-else-if="showFavoritesEmpty" class="clean-empty fav-empty" data-testid="favorites-empty">
          <Star :size="32" :stroke-width="1.75" class="clean-icon" />
          <div class="clean-title">当前已加载的 {{ files.state.items.length }} 项里，没有符合本机收藏 / 标签筛选的项目</div>
          <div class="muted-text">
            本机收藏与标签只保存在此设备，不跨设备同步；筛选只作用于当前已加载的目录列表，不会向云端做全量检索。
          </div>
          <button type="button" class="btn btn-secondary btn-sm" data-testid="favorites-empty-clear" @click="favorites.clearFilter()">
            清除本机筛选
          </button>
        </div>
        <FileTable v-else-if="ui.state.viewMode === 'list' || listLoading" :items="listItems" :loading="listLoading" />
        <FileGrid v-else :items="listItems" />
      </template>
    </div>
  </div>
</template>

<style scoped>
.files-view {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  background: var(--bg);
}
.workbar {
  height: var(--workbar-h);
  flex-shrink: 0;
  padding: 0 var(--space-4);
  display: flex;
  align-items: center;
  gap: var(--space-2);
}
.content-area > .table-scroll {
  margin: 0 var(--space-4) var(--space-3);
  background: var(--surface);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-card);
}
.content-area > .file-grid {
  margin: 0 var(--space-4) var(--space-3);
}
.filter-count {
  font-size: var(--text-xs);
  color: var(--muted);
  white-space: nowrap;
}
.content-area {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  position: relative;
}
.refresh-err-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  padding: var(--space-1) var(--space-4);
  background: var(--danger-bg);
  color: var(--danger-ink);
  font-size: var(--text-xs);
}
.placeholder-overlay {
  flex: 1;
  overflow-y: auto;
}
.clean-empty {
  min-height: 260px;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--space-2);
  padding: var(--space-12) var(--space-6);
}
.clean-icon {
  color: var(--muted);
  margin-bottom: var(--space-1);
}
.clean-title {
  font-size: var(--text-lg);
  font-weight: 500;
  color: var(--ink);
}
.fav-empty {
  flex: 1;
  text-align: center;
}
.fav-empty .muted-text {
  max-width: 460px;
  line-height: 1.6;
}
.fav-empty .btn {
  margin-top: var(--space-2);
}
</style>
