<script setup lang="ts">
/**
 * F22-A 设置项：缩略图磁盘缓存占用/统计展示 + 清空。
 * 缓存本体在 Rust 端（AppData/cache/thumbnails）；这里只调用两个只读/清理命令，不接触文件系统。
 */
import { computed, onMounted, ref } from 'vue';
import { LoaderCircle, RefreshCw, Trash2 } from '@lucide/vue';
import { thumbnailsApi, type ThumbnailCacheStats } from '../../api/thumbnails';
import { fmtSize } from '../../utils/format';
import { isTauriRuntime, parseIpcError } from '../../utils/error';

const available = isTauriRuntime();
const stats = ref<ThumbnailCacheStats | null>(null);
const loading = ref(false);
const clearing = ref(false);
const error = ref('');
const notice = ref('');

const ttlLabel = computed(() => {
  const s = stats.value?.ttlSeconds ?? 0;
  if (s <= 0) return '';
  if (s % 86400 === 0) return `${s / 86400} 天`;
  if (s % 3600 === 0) return `${s / 3600} 小时`;
  return `${s} 秒`;
});

const load = async () => {
  if (!available || clearing.value) return;
  loading.value = true;
  error.value = '';
  try {
    stats.value = await thumbnailsApi.stats();
  } catch (e) {
    error.value = `读取缩略图缓存状态失败：${parseIpcError(e).message || '未知错误'}`;
  } finally {
    loading.value = false;
  }
};

const clearCache = async () => {
  if (!available || clearing.value || loading.value) return;
  clearing.value = true;
  error.value = '';
  notice.value = '';
  try {
    const r = await thumbnailsApi.clearCache();
    notice.value = r.removedEntries > 0
      ? `已清空 ${r.removedEntries} 个缩略图缓存（释放 ${fmtSize(r.freedBytes)}）`
      : '缓存已是空的';
    await load();
  } catch (e) {
    error.value = `清空缩略图缓存失败：${parseIpcError(e).message || '未知错误'}`;
  } finally {
    clearing.value = false;
  }
};

onMounted(() => { void load(); });
</script>

<template>
  <section class="setting-block thumb-cache-block" data-testid="thumbnail-cache-settings">
    <div class="thumb-cache-head">
      <span class="thumb-cache-title">缩略图磁盘缓存</span>
      <span v-if="stats && available" class="thumb-cache-summary" data-testid="thumbnail-cache-summary">
        {{ stats.entries }} 项 · {{ fmtSize(stats.totalBytes) }} / {{ fmtSize(stats.maxBytes) }}
      </span>
    </div>

    <p v-if="!available" class="muted-text thumb-cache-note">仅桌面应用内可用。</p>
    <template v-else>
      <p v-if="loading && !stats" class="muted-text thumb-cache-note">正在读取缓存状态…</p>
      <p v-if="stats && !stats.dirAvailable" class="error-text thumb-cache-note">
        缓存目录当前不可写，缩略图将直接在线加载、不再写入磁盘。
      </p>
      <p v-else-if="stats && stats.entries === 0" class="muted-text thumb-cache-note">
        暂无缓存的图片缩略图。浏览图片后会按需缓存，容量上限 {{ fmtSize(stats.maxBytes) }}<template v-if="ttlLabel">，超过 {{ ttlLabel }} 未使用的条目会被自动清理</template>。
      </p>
      <p v-else-if="stats" class="muted-text thumb-cache-note">
        图片缩略图会按需缓存到本机，容量上限 {{ fmtSize(stats.maxBytes) }}（超出时淘汰最久未用的条目）<template v-if="ttlLabel">，超过 {{ ttlLabel }} 未使用的条目会被自动清理</template>。清空后不影响云端文件。
      </p>

      <div v-if="stats" class="thumb-cache-stats" data-testid="thumbnail-cache-stats">
        <span>命中 {{ stats.hits }}</span>
        <span>下载 {{ stats.downloads }}</span>
        <span>淘汰 {{ stats.evictions }}</span>
        <span>过期清理 {{ stats.expiredRemoved }}</span>
        <span>损坏丢弃 {{ stats.corruptedRemoved }}</span>
        <span v-if="stats.failures">下载失败 {{ stats.failures }}</span>
      </div>

      <div class="thumb-cache-actions">
        <button
          type="button"
          class="btn btn-sm btn-secondary"
          data-testid="thumbnail-cache-clear-btn"
          :disabled="clearing || loading || !stats"
          :aria-busy="clearing ? 'true' : undefined"
          @click="clearCache"
        >
          <LoaderCircle v-if="clearing" class="spin" :size="14" />
          <Trash2 v-else :size="14" />
          {{ clearing ? '正在清空…' : '清空缓存' }}
        </button>
        <button
          type="button"
          class="btn btn-sm btn-secondary"
          data-testid="thumbnail-cache-refresh-btn"
          :disabled="loading || clearing"
          @click="load"
        >
          <RefreshCw :size="14" :class="{ spin: loading }" />
          刷新
        </button>
        <span v-if="notice" class="thumb-cache-notice" role="status" data-testid="thumbnail-cache-notice">{{ notice }}</span>
      </div>
      <p v-if="error" class="error-text thumb-cache-note" role="alert">{{ error }}</p>
    </template>
  </section>
</template>

<style scoped>
.thumb-cache-block {
  border-top: 1px solid var(--border-subtle);
  padding-top: var(--space-3);
}
.thumb-cache-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: var(--space-3);
}
.thumb-cache-title {
  font-size: var(--text-sm);
  font-weight: 600;
  color: var(--ink);
}
.thumb-cache-summary {
  font-size: var(--text-xs);
  color: var(--ink-secondary);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}
.thumb-cache-note {
  margin: 0;
  font-size: var(--text-xs);
  line-height: 1.5;
}
.thumb-cache-stats {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-1) var(--space-3);
  font-size: var(--text-xs);
  color: var(--muted);
  font-variant-numeric: tabular-nums;
}
.thumb-cache-actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--space-2);
}
.thumb-cache-notice {
  font-size: var(--text-xs);
  color: var(--success-ink);
}
.spin {
  animation: thumb-cache-spin 0.9s linear infinite;
}
@keyframes thumb-cache-spin {
  to { transform: rotate(360deg); }
}
@media (prefers-reduced-motion: reduce) {
  .spin { animation: none; }
}
</style>
