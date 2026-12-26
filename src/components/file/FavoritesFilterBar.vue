<script setup lang="ts">
import { watch } from 'vue';
import { Settings2, Star, X } from '@lucide/vue';
import { useFavoritesStore } from '../../stores/favorites';
import { useFilesStore } from '../../stores/files';
import { useAuthStore } from '../../stores/auth';
import FavoriteTagsDialog from './FavoriteTagsDialog.vue';
import TagManagerDialog from './TagManagerDialog.vue';

const favorites = useFavoritesStore();
const files = useFilesStore();
const auth = useAuthStore();

// 每次进入文件视图都从磁盘重新读取当前账号 × 域 × cloudId 的本机桶，避免沿用上一账号/上一域的内存态。
let lastAccount = '';
favorites.resetFavorites();
watch(
  () => [auth.state.status?.account || '', auth.loggedIn.value, files.state.domain, files.state.cloudId] as const,
  ([account, loggedIn, domain, cloudId]) => {
    if (!loggedIn) {
      lastAccount = '';
      favorites.resetFavorites();
      return;
    }
    if (account !== lastAccount) {
      lastAccount = account;
      favorites.resetFavorites();
    }
    void favorites.syncScope(domain, cloudId);
  },
  { immediate: true },
);
</script>

<template>
  <div class="fav-bar" data-testid="favorites-filter-bar" role="region" aria-label="本机收藏与标签">
    <span
      class="fav-local"
      data-testid="favorites-local-badge"
      title="本机收藏/标签仅保存在此设备，不跨设备同步，也不写回云盘；筛选只作用于当前已加载的目录列表"
    >
      <Star :size="12" :stroke-width="1.75" />
      本机收藏/标签 · 不跨设备同步
    </span>

    <button
      type="button"
      class="fav-pill"
      :class="{ active: favorites.state.filter.starredOnly }"
      data-testid="filter-starred-btn"
      :aria-pressed="favorites.state.filter.starredOnly"
      title="只显示在本机收藏过的文件/文件夹（仅当前已加载列表）"
      @click="favorites.toggleStarFilter()"
    >
      <Star :size="13" :stroke-width="1.75" :fill="favorites.state.filter.starredOnly ? 'currentColor' : 'none'" />
      <span>本机已收藏</span>
      <span class="fav-count">{{ favorites.favoriteCount.value }}</span>
    </button>

    <span v-if="favorites.state.bucket.tags.length" class="fav-sep" aria-hidden="true" />

    <div v-if="favorites.state.bucket.tags.length" class="fav-tag-list" role="group" aria-label="按本机标签筛选">
      <button
        v-for="tag in favorites.state.bucket.tags"
        :key="tag.id"
        type="button"
        class="fav-pill tag-pill"
        :class="{ active: favorites.state.filter.tagIds.includes(tag.id) }"
        :data-testid="`filter-tag-${tag.id}`"
        :aria-pressed="favorites.state.filter.tagIds.includes(tag.id)"
        :title="`本机标签：${tag.name}（${favorites.tagUsageCount(tag.id)} 个文件打过此标签）`"
        @click="favorites.toggleTagFilter(tag.id)"
      >
        <span class="hash">#</span>{{ tag.name }}
      </button>
    </div>

    <span v-if="favorites.state.filter.tagIds.length > 1" class="fav-match" role="group" aria-label="标签匹配方式">
      <button
        type="button"
        class="fav-mini"
        :class="{ active: favorites.state.filter.match === 'any' }"
        data-testid="tag-match-any"
        :aria-pressed="favorites.state.filter.match === 'any'"
        @click="favorites.setTagMatch('any')"
      >
        任一
      </button>
      <button
        type="button"
        class="fav-mini"
        :class="{ active: favorites.state.filter.match === 'all' }"
        data-testid="tag-match-all"
        :aria-pressed="favorites.state.filter.match === 'all'"
        @click="favorites.setTagMatch('all')"
      >
        全部
      </button>
    </span>

    <button
      v-if="favorites.filterActive.value"
      type="button"
      class="btn btn-sm btn-ghost fav-clear"
      data-testid="clear-favorites-filter"
      @click="favorites.clearFilter()"
    >
      <X :size="13" :stroke-width="1.75" />
      <span>清除筛选</span>
    </button>

    <span class="fav-spacer" />

    <span v-if="favorites.state.loading" class="fav-loading">读取本机数据…</span>
    <span v-if="favorites.state.error" class="fav-error" role="alert" data-testid="favorites-error" :title="favorites.state.error">
      {{ favorites.state.error }}
    </span>
    <button type="button" class="btn btn-sm btn-ghost fav-manage" data-testid="manage-tags-btn" @click="favorites.openManager()">
      <Settings2 :size="14" :stroke-width="1.75" />
      <span>管理标签</span>
    </button>

    <FavoriteTagsDialog />
    <TagManagerDialog />
  </div>
</template>

<style scoped>
.fav-bar {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  padding: 5px var(--space-4);
  border-bottom: 1px solid var(--border-subtle);
  background: var(--surface);
  font-size: var(--text-xs);
}
.fav-local {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 2px 8px;
  border-radius: 999px;
  background: var(--warning-bg);
  color: var(--warning-ink);
  font-weight: 500;
  white-space: nowrap;
}
.fav-pill {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 24px;
  padding: 0 9px;
  border-radius: 999px;
  border: 1px solid var(--border);
  background: var(--surface);
  color: var(--ink-secondary);
  font-size: var(--text-xs);
  cursor: pointer;
  white-space: nowrap;
  max-width: 180px;
  overflow: hidden;
  text-overflow: ellipsis;
}
.fav-pill:hover {
  border-color: var(--accent);
  color: var(--ink);
}
.fav-pill:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 1px;
}
.fav-pill.active {
  background: var(--accent-soft);
  border-color: var(--accent);
  color: var(--accent-ink);
  font-weight: 500;
}
.tag-pill .hash {
  color: var(--muted);
}
.fav-count {
  font-variant-numeric: tabular-nums;
  color: var(--muted);
}
.fav-pill.active .fav-count {
  color: var(--accent-ink);
}
.fav-sep {
  width: 1px;
  height: 16px;
  background: var(--border);
}
.fav-tag-list {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
  align-items: center;
}
.fav-match {
  display: inline-flex;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  overflow: hidden;
}
.fav-mini {
  height: 22px;
  padding: 0 7px;
  border: 0;
  background: var(--surface);
  color: var(--muted);
  font-size: var(--text-xs);
  cursor: pointer;
}
.fav-mini.active {
  background: var(--accent-soft);
  color: var(--accent-ink);
  font-weight: 500;
}
.fav-clear {
  height: 24px;
  padding: 0 6px;
}
.fav-spacer {
  flex: 1;
}
.fav-loading {
  color: var(--muted);
}
.fav-error {
  max-width: 260px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--danger-ink);
}
.fav-manage {
  height: 24px;
}
</style>
