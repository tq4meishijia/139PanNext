<script setup lang="ts">

import type { FileItem } from '../../types/api';
import { useFilesStore } from '../../stores/files';
import { useUiStore } from '../../stores/ui';
import { fmtSize } from '../../utils/format';
import { buildItemMenu } from '../../utils/fileMenu';
import FileThumbnail from './FileThumbnail.vue';

defineProps<{
  items: FileItem[];
}>();

const files = useFilesStore();
const ui = useUiStore();
</script>

<template>
  <div class="file-grid" data-testid="file-grid" role="grid" aria-label="文件网格视图">
    <div
      v-for="item in items"
      :key="item.id"
      class="grid-card"
      :class="{ 'grid-selected': files.state.selectedIds.includes(item.id) }"
      data-testid="file-row"
      :data-id="item.id"
      :data-name="item.name"
      role="gridcell"
      tabindex="0"
      :aria-selected="files.state.selectedIds.includes(item.id)"
      :title="item.name"
      @click="files.selectClick(item.id, { ctrl: $event.ctrlKey || $event.metaKey, shift: $event.shiftKey })"
      @dblclick="files.openItem(item)"
      @contextmenu.prevent="ui.openContextMenu($event.clientX, $event.clientY, buildItemMenu(item), $event.currentTarget as HTMLElement)"
      @keydown.enter.prevent="files.openItem(item)"
    >
      <input
        type="checkbox"
        class="grid-check"
        :class="{ visible: files.state.selectedIds.includes(item.id) }"
        data-testid="file-select-checkbox"
        :checked="files.state.selectedIds.includes(item.id)"
        :aria-label="`选择 ${item.name}`"
        @click.stop="files.toggleCheckbox(item.id, ($event.target as HTMLInputElement).checked)"
      />
      <div class="grid-thumb">
        <!-- F22：懒加载 + 后端磁盘缓存缩略图；失败/加载中降级为现有文件类型图标 -->
        <FileThumbnail :item="item" :size="40" variant="grid" />
      </div>
      <div class="grid-name" :title="item.name">{{ item.name }}</div>
      <div class="grid-meta">{{ item.isDir ? '—' : fmtSize(item.size) }}</div>
    </div>
  </div>
</template>

<style scoped>
.file-grid {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: var(--space-4);
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(148px, 1fr));
  gap: var(--space-3);
  align-content: start;
}
.grid-card {
  position: relative;
  padding: var(--space-3) var(--space-2) 10px;
  border-radius: var(--radius-md);
  border: 1px solid transparent;
  cursor: default;
  outline: none;
}
.grid-card:hover {
  background: var(--surface);
  border-color: var(--border-subtle);
}
.grid-selected,
.grid-selected:hover {
  background: var(--accent-soft);
  border-color: var(--accent);
  box-shadow: inset 0 0 0 1px var(--accent);
}
.grid-check {
  position: absolute;
  top: var(--space-3);
  left: var(--space-3);
  z-index: 1;
  accent-color: var(--accent);
  width: 14px;
  height: 14px;
  opacity: 0;
}
.grid-card:hover .grid-check,
.grid-check.visible,
.grid-check:focus-visible {
  opacity: 1;
}
.grid-thumb {
  height: 88px;
  border-radius: var(--radius-sm);
  background: var(--surface-inset);
  display: flex;
  align-items: center;
  justify-content: center;
  overflow: hidden;
  margin-bottom: var(--space-2);
}
.thumb-img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}
.grid-name {
  font-size: var(--text-sm);
  color: var(--ink);
  line-height: 1.35;
  min-height: 35px;
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
  word-break: break-all;
}
.grid-meta {
  font-size: var(--text-xs);
  color: var(--muted);
  margin-top: var(--space-1);
}
@media (max-width: 1079px) {
  .file-grid {
    grid-template-columns: repeat(auto-fill, minmax(124px, 1fr));
  }
}
</style>
