<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { Copy, Download, FolderInput, Star, Tag, Trash2, X } from '@lucide/vue';
import { useFavoritesStore } from '../../stores/favorites';
import { useFilesStore } from '../../stores/files';
import { useUiStore } from '../../stores/ui';

const files = useFilesStore();
const favorites = useFavoritesStore();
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

function onBatchDownload() {
  if (files.isShareView.value) void files.downloadShareSelected(files.selectedItems.value);
  else void files.downloadFiles(files.selectedItems.value);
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
    <button type="button" class="btn btn-sm btn-ghost" @click="onBatchDownload">
      <Download :size="16" :stroke-width="1.75" />
      <span>下载</span>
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
  height: 40px;
  padding: 0 var(--space-3);
  border-radius: var(--radius-md);
  background: var(--surface);
  border: 1px solid var(--border);
  box-shadow: var(--shadow-md);
  display: flex;
  align-items: center;
  gap: var(--space-1);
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
