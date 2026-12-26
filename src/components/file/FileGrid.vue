<script setup lang="ts">
import { ref } from 'vue';
import type { FileItem } from '../../types/api';
import { useFilesStore } from '../../stores/files';
import { useUiStore } from '../../stores/ui';
import { fmtSize } from '../../utils/format';
import { buildItemMenu } from '../../utils/fileMenu';
import FileTypeIcon from './FileTypeIcon.vue';

defineProps<{
  items: FileItem[];
}>();

const files = useFilesStore();
const ui = useUiStore();
const brokenThumbs = ref<string[]>([]);

function onThumbError(id: string) {
  if (!brokenThumbs.value.includes(id)) brokenThumbs.value.push(id);
}
</script>

<template>
  <div class="file-grid" data-testid="file-grid" data-tab-scroll="files-grid" role="grid" aria-label="文件网格视图">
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
        <img
          v-if="item.thumb && !brokenThumbs.includes(item.id)"
          :src="item.thumb"
          :alt="item.name"
          loading="lazy"
          decoding="async"
          class="thumb-img"
          @error="onThumbError(item.id)"
        />
        <FileTypeIcon v-else :name="item.name" :is-dir="item.isDir" :size="40" />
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
