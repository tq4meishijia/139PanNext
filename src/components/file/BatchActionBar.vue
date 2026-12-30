<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { Copy, Download, FolderArchive, FolderInput, Share2, Star, Tag, Trash2, X } from '@lucide/vue';
import { useFavoritesStore } from '../../stores/favorites';
import { useFilesStore } from '../../stores/files';
import { useShareManageStore } from '../../stores/shareManage';
import { useUiStore } from '../../stores/ui';

const files = useFilesStore();
const favorites = useFavoritesStore();
const share = useShareManageStore();
const ui = useUiStore();
const selectAllRef = ref<HTMLInputElement | null>(null);

const selectedInView = computed(() =>
  files.displayItems.value.filter((i) => files.state.selectedIds.includes(i.id)),
);

watch(
  [selectedInView, () => files.displayItems.value.length],
  () => {
    if (!selectAllRef.value) return;
    const all = files.displayItems.value.length > 0 && selectedInView.value.length === files.displayItems.value.length;
    selectAllRef.value.checked = all;
    selectAllRef.value.indeterminate = selectedInView.value.length > 0 && !all;
  },
  { immediate: true },
);

function onCheckAll(e: Event) {
  files.setSelectAll((e.target as HTMLInputElement).checked);
}

// 所选包含文件夹时，批量入口变为“打包下载”：由服务端生成一个 ZIP 后交给 aria2
const batchHasDir = computed(() => selectedInView.value.some((i) => i.isDir));
const batchBusy = computed(() => batchHasDir.value && files.archiveActive.value);
const batchLabel = computed(() => (batchBusy.value ? '打包中…' : batchHasDir.value ? '打包下载' : '下载'));
const batchTitle = computed(() => {
  if (!batchHasDir.value) return '下载所选文件';
  if (files.isShareView.value) return '分享内容暂不支持打包下载，请进入文件夹后选择文件下载';
  if (batchBusy.value) return '已有文件夹正在打包生成 ZIP，请等待完成或先取消当前打包';
  return '将所选文件夹/文件打包为 ZIP 后下载（仅个人云新版）';
});

function onBatchDownload() {
  void files.downloadFiles(files.selectedItems.value);
}

const allSelectedFav = computed(
  () => selectedInView.value.length > 0 && selectedInView.value.every((i) => favorites.isFavorite(i.id)),
);

async function onBatchStar() {
  const ok = await favorites.toggleStarMany(selectedInView.value);
  if (!ok) ui.pushToast({ type: 'error', message: favorites.state.error || '收藏操作失败' });
}

function onBatchTags() {
  favorites.openTagDialog(selectedInView.value);
}

function onBatchShare() {
  if (!files.canWrite.value) return;
  share.openCreate(files.selectedItems.value.map((it) => ({ id: it.id, name: it.name, isDir: it.isDir })));
}
</script>

<template>
  <div class="batch-bar" data-testid="batch-bar" role="toolbar" aria-label="批量操作">
    <input
      ref="selectAllRef"
      type="checkbox"
      class="batch-check"
      aria-label="全选当前目录"
      title="全选当前目录"
      @change="onCheckAll"
      @click.stop
    />
    <span class="batch-count">已选 <strong class="num">{{ files.state.selectedIds.length }}</strong> 项</span>
    <span class="batch-sep" />
    <button
      type="button"
      class="btn btn-sm btn-ghost"
      data-testid="batch-download-btn"
      :disabled="batchBusy"
      :title="batchTitle"
      @click="onBatchDownload"
    >
      <FolderArchive v-if="batchHasDir" :size="16" :stroke-width="1.75" />
      <Download v-else :size="16" :stroke-width="1.75" />
      <span>{{ batchLabel }}</span>
    </button>
    <template v-if="!files.isShareView.value">
      <button
        type="button"
        class="btn btn-sm btn-ghost"
        data-testid="batch-star-btn"
        :title="allSelectedFav ? '取消本机收藏（仅此设备，不跨设备同步）' : '加入本机收藏（仅此设备，不跨设备同步）'"
        :aria-pressed="allSelectedFav"
        @click="onBatchStar"
      >
        <Star :size="16" :stroke-width="1.75" :fill="allSelectedFav ? 'currentColor' : 'none'" />
        <span>{{ allSelectedFav ? '取消收藏' : '收藏' }}</span>
      </button>
      <button
        type="button"
        class="btn btn-sm btn-ghost"
        data-testid="batch-tags-btn"
        title="给所选项目添加/移除本机标签（仅此设备，不跨设备同步）"
        @click="onBatchTags"
      >
        <Tag :size="16" :stroke-width="1.75" />
        <span>标签</span>
      </button>
    </template>
    <template v-if="files.canWrite.value">
      <button
        type="button"
        class="btn btn-sm btn-ghost"
        data-testid="batch-share-btn"
        title="为所选文件或文件夹创建分享链接"
        @click="onBatchShare"
      >
        <Share2 :size="16" :stroke-width="1.75" />
        <span>分享</span>
      </button>
      <button
        type="button"
        class="btn btn-sm btn-ghost"
        title="移动到指定目录"
        @click="files.state.moveCopyMode = 'move'"
      >
        <FolderInput :size="16" :stroke-width="1.75" />
        <span>移动</span>
      </button>
      <button
        type="button"
        class="btn btn-sm btn-ghost"
        title="复制到指定目录"
        @click="files.state.moveCopyMode = 'copy'"
      >
        <Copy :size="16" :stroke-width="1.75" />
        <span>复制</span>
      </button>
      <button
        type="button"
        class="btn btn-sm btn-danger-text"
        data-testid="batch-delete-btn"
        @click="files.state.deleteItems = []; files.state.deleteOpen = true"
      >
        <Trash2 :size="16" :stroke-width="1.75" />
        <span>删除</span>
      </button>
    </template>
    <button type="button" class="btn btn-sm btn-ghost" @click="files.clearSelection()">
      <X :size="16" :stroke-width="1.75" />
      <span>取消选择</span>
    </button>
  </div>
</template>

<style scoped>
.batch-bar {
  position: absolute;
  bottom: var(--space-6);
  left: 50%;
  transform: translateX(-50%);
  max-width: calc(100% - var(--space-6));
  z-index: var(--z-dropdown);
  height: 44px;
  padding: 0 var(--space-2) 0 var(--space-4);
  border-radius: var(--radius-lg);
  background: var(--surface);
  border: 1px solid var(--border-subtle);
  box-shadow: var(--shadow-md);
  display: flex;
  align-items: center;
  gap: 2px;
  white-space: nowrap;
}
.batch-check {
  accent-color: var(--accent);
  width: 14px;
  height: 14px;
}
.batch-count {
  font-size: var(--text-sm);
  color: var(--ink);
}
.batch-count strong {
  font-weight: 500;
}
.batch-sep {
  width: 1px;
  height: 18px;
  background: var(--border);
  margin: 0 var(--space-1);
}
</style>
