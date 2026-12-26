<script setup lang="ts">
import { computed, ref } from 'vue';
import { Star } from '@lucide/vue';
import type { FileItem } from '../../types/api';
import { useFavoritesStore } from '../../stores/favorites';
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
const favorites = useFavoritesStore();
const brokenThumbs = ref<string[]>([]);
const isShareView = computed(() => files.isShareView.value);

function favOf(id: string) {
  return favorites.isFavorite(id);
}

function tagsOf(id: string) {
  return favorites.tagsOf(id);
}

async function onToggleStar(item: FileItem) {
  if (isShareView.value) return;
  const ok = await favorites.toggleStar(item);
  if (!ok) {
    ui.pushToast({ type: 'error', message: favorites.state.error || `收藏操作失败：${item.name}` });
  }
}

function onThumbError(id: string) {
  if (!brokenThumbs.value.includes(id)) brokenThumbs.value.push(id);
}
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
      <div class="grid-meta">
        <span>{{ item.isDir ? '—' : fmtSize(item.size) }}</span>
        <button
          v-if="!isShareView"
          type="button"
          class="icon-btn icon-btn-sm grid-star"
          :class="{ 'is-fav': favOf(item.id) }"
          data-testid="grid-star-btn"
          :aria-pressed="favOf(item.id)"
          :aria-label="favOf(item.id) ? `取消收藏 ${item.name}` : `收藏 ${item.name}（仅本机）`"
          :title="favOf(item.id) ? '取消本机收藏（不跨设备同步）' : '本机收藏（仅此设备，不跨设备同步）'"
          @click.stop="onToggleStar(item)"
          @dblclick.stop
        >
          <Star :size="14" :stroke-width="1.75" :fill="favOf(item.id) ? 'currentColor' : 'none'" />
        </button>
      </div>
      <div v-if="tagsOf(item.id).length || item.starred || (item.userTags && item.userTags.length)" class="grid-fav-chips" data-testid="grid-fav-chips">
        <span
          v-for="tag in tagsOf(item.id).slice(0, 2)"
          :key="tag.id"
          class="grid-chip"
          :data-testid="`grid-tag-chip-${tag.id}`"
          :title="`本机标签：# ${tag.name}（仅此设备）`"
        >
          # {{ tag.name }}
        </span>
        <span v-if="tagsOf(item.id).length > 2" class="grid-chip" :title="tagsOf(item.id).map((t) => '#' + t.name).join('、')">
          +{{ tagsOf(item.id).length - 2 }}
        </span>
        <span
          v-if="item.starred && !favOf(item.id)"
          class="grid-chip cloud-chip"
          title="云端列表返回的 starred 字段（只读提示）：不计入本机收藏，也不会被写回"
        >
          云收藏
        </span>
        <span
          v-if="item.userTags && item.userTags.length"
          class="grid-chip cloud-chip"
          :title="`云端列表返回的 userTags 字段（只读提示，不回写）：${item.userTags.join('、')}`"
        >
          云标签 {{ item.userTags.length }}
        </span>
      </div>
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
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: var(--text-xs);
  color: var(--muted);
  margin-top: var(--space-1);
}
.grid-star {
  width: 22px;
  height: 22px;
  margin: -3px -4px -3px 0;
  color: var(--muted);
}
.grid-star:hover {
  color: var(--warning-ink, #b45309);
}
.grid-star.is-fav {
  color: #e0a416;
}
.grid-fav-chips {
  display: flex;
  flex-wrap: wrap;
  gap: 3px;
  margin-top: 4px;
  max-height: 40px;
  overflow: hidden;
}
.grid-chip {
  display: inline-flex;
  align-items: center;
  height: 17px;
  max-width: 100%;
  padding: 0 5px;
  border-radius: 999px;
  border: 1px solid var(--border);
  background: var(--surface-inset, var(--surface));
  color: var(--ink-secondary);
  font-size: 10px;
  line-height: 1;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.cloud-chip {
  border-style: dashed;
  color: var(--muted);
}
@media (max-width: 1079px) {
  .file-grid {
    grid-template-columns: repeat(auto-fill, minmax(124px, 1fr));
  }
}
</style>
