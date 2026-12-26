<script setup lang="ts">
/**
 * F05 全盘搜索结果面板：覆盖在目录内容区上方（不动原目录状态）。
 * 只展示后端 `search_files` 已脱敏的结果字段；owner 手机号从不进入前端数据。
 */
import { computed } from 'vue';
import { Download, Link2, LoaderCircle, RefreshCw, Search, X } from '@lucide/vue';
import { useSearchStore } from '../../stores/search';
import { useFilesStore } from '../../stores/files';
import { useUiStore, type MenuItemDef } from '../../stores/ui';
import type { SearchFileItem, SearchTypeFilter } from '../../types/api';
import {
  SEARCH_KEYWORD_MAX_CHARS,
  buildSearchResultLocation,
  searchItemToFileItem,
} from '../../utils/search';
import { fmtSize, fmtTime } from '../../utils/format';
import FileTypeIcon from '../file/FileTypeIcon.vue';

const emit = defineEmits<{
  (e: 'open', item: SearchFileItem): void;
  (e: 'close'): void;
}>();

const search = useSearchStore();
const files = useFilesStore();
const ui = useUiStore();

const st = computed(() => search.state);

/** 类型筛选由后端在每页结果上过滤，这里直接展示返回的 items。 */
const items = computed(() => st.value.items);

const filterOptions: { value: SearchTypeFilter; label: string }[] = [
  { value: 'all', label: '全部' },
  { value: 'folder', label: '仅文件夹' },
  { value: 'file', label: '仅文件' },
];

const showInitialLoading = computed(
  () => st.value.loading && items.value.length === 0 && !st.value.error,
);
const showError = computed(
  () => !st.value.loading && !!st.value.error && items.value.length === 0,
);
const showAppendError = computed(
  () => !st.value.loading && !!st.value.error && items.value.length > 0,
);
const showEmpty = computed(
  () =>
    !st.value.loading &&
    !st.value.error &&
    items.value.length === 0 &&
    st.value.searched,
);

const emptyTitle = computed(() => {
  const kw = st.value.keyword || st.value.query.trim();
  return `未找到与「${kw}」匹配的文件`;
});

/**
 * 结果所处的目录（面包屑文本）：优先服务端 namePath，否则用与导航一致的推导结果。
 */
function locationLabel(item: SearchFileItem): string {
  const raw = (item.namePath || '').trim();
  if (raw) return raw;
  try {
    const { crumbs } = buildSearchResultLocation(item);
    const names = crumbs.map((c) => c.name);
    if (item.isDir) return '/' + names.join('/');
    // 文件定位到所在目录
    return names.length <= 1 ? '根目录' : '/' + names.join('/');
  } catch {
    return '未知位置';
  }
}

function openItem(item: SearchFileItem): void {
  emit('open', item);
}

function onClose(): void {
  emit('close');
}

async function download(item: SearchFileItem): Promise<void> {
  if (item.isDir) return;
  try {
    await files.downloadFiles([searchItemToFileItem(item)]);
  } catch {
    ui.pushToast({ type: 'error', message: '下载失败，请稍后重试' });
  }
}

async function copyDirectLink(item: SearchFileItem): Promise<void> {
  if (item.isDir) return;
  try {
    await files.showDirectLink(searchItemToFileItem(item), 'personal_new');
  } catch {
    ui.pushToast({ type: 'error', message: '获取下载直链失败，请稍后重试' });
  }
}

async function copyPath(item: SearchFileItem): Promise<void> {
  const text = locationLabel(item);
  try {
    await navigator.clipboard.writeText(text);
    ui.pushToast({ type: 'success', message: '已复制路径' });
  } catch {
    ui.pushToast({ type: 'error', message: '复制失败，请检查剪贴板权限' });
  }
}

function openMenu(e: MouseEvent, item: SearchFileItem): void {
  const dirOnlyTitle = '文件夹请进入后选择文件下载';
  const menu: MenuItemDef[] = [
    {
      id: 'open',
      label: item.isDir ? '打开文件夹' : '打开所在目录',
      bold: true,
      onSelect: () => openItem(item),
    },
    {
      id: 'download',
      label: '下载',
      disabled: item.isDir,
      title: item.isDir ? dirOnlyTitle : undefined,
      onSelect: () => void download(item),
    },
    {
      id: 'direct-link',
      label: '复制下载直链',
      disabled: item.isDir,
      title: item.isDir ? dirOnlyTitle : undefined,
      onSelect: () => void copyDirectLink(item),
    },
  ];
  menu.push({
    id: 'copy-path',
    label: item.isDir ? '复制文件夹路径' : '复制所在目录',
    dividerBefore: true,
    onSelect: () => void copyPath(item),
  });
  ui.openContextMenu(e.clientX, e.clientY, menu);
}

function setFilter(value: SearchTypeFilter): void {
  search.setTypeFilter(value);
}

function retry(): void {
  search.retry();
}

const pageSizeLabel = computed(() => `每页 ${st.value.pageSize} 条`);
const endpointHint = computed(
  () => `仅搜索个人云新版（personal_new）全盘；关键词最多 ${SEARCH_KEYWORD_MAX_CHARS} 个字符。`,
);
</script>

<template>
  <section
    class="search-panel"
    data-testid="search-results-panel"
    role="region"
    aria-label="全盘搜索结果"
    @keydown.esc.stop.prevent="onClose"
  >
    <header class="sp-header">
      <div class="sp-title">
        <Search :size="18" :stroke-width="1.75" class="sp-title-icon" />
        <span class="sp-title-text">全盘搜索</span>
        <span class="sp-keyword" data-testid="search-result-keyword">「{{ st.keyword }}」</span>
        <span v-if="st.searched && !st.error" class="sp-total" data-testid="search-total">
          共 {{ st.totalExact ? '' : '约 ' }}{{ st.total }} 条
        </span>
      </div>

      <div class="sp-filters" role="group" aria-label="结果类型筛选">
        <button
          v-for="f in filterOptions"
          :key="f.value"
          type="button"
          class="sp-filter-btn"
          :class="{ active: st.typeFilter === f.value }"
          :aria-pressed="st.typeFilter === f.value"
          :data-testid="`search-filter-${f.value}`"
          @click="setFilter(f.value)"
        >
          {{ f.label }}
        </button>
      </div>

      <button
        type="button"
        class="sp-close"
        data-testid="search-close-btn"
        title="关闭搜索 (Esc)"
        aria-label="关闭搜索并返回目录"
        @click="onClose"
      >
        <X :size="18" :stroke-width="1.75" />
      </button>
    </header>

    <p v-if="st.typeFilter !== 'all'" class="sp-hint" data-testid="search-filter-hint">
      类型筛选仅作用于每页已加载的结果；服务端按全部类型计数与判断是否还有更多，当前页没有时可继续「加载更多」。
    </p>

    <div v-if="showAppendError" class="sp-error-bar" data-testid="search-append-error" role="alert">
      <span class="sp-error-text">{{ st.error }}</span>
      <button
        type="button"
        class="btn btn-sm btn-secondary"
        data-testid="search-append-retry-btn"
        @click="retry"
      >
        <RefreshCw :size="14" :stroke-width="1.75" /> 重试
      </button>
    </div>

    <!-- 首次加载 / 新关键词搜索中 -->
    <div v-if="showInitialLoading" class="sp-state" data-testid="search-loading" aria-live="polite">
      <LoaderCircle :size="26" class="spin sp-state-icon" />
      <div class="sp-state-title">正在搜索「{{ st.keyword }}」…</div>
      <div class="sp-state-desc">正在搜索个人云全盘文件，请稍候</div>
    </div>

    <!-- 首次加载失败 / 关键词非法 -->
    <div v-else-if="showError" class="sp-state" data-testid="search-error" role="alert">
      <div class="sp-state-title sp-error-title">搜索失败</div>
      <div class="sp-state-desc sp-error-text" data-testid="search-error-message">{{ st.error }}</div>
      <div class="sp-state-actions">
        <button
          type="button"
          class="btn btn-sm btn-primary"
          data-testid="search-retry-btn"
          @click="retry"
        >
          <RefreshCw :size="14" :stroke-width="1.75" /> 重试
        </button>
        <button type="button" class="btn btn-sm btn-secondary" @click="onClose">返回目录</button>
      </div>
    </div>

    <!-- 空结果 -->
    <div v-else-if="showEmpty" class="sp-state" data-testid="search-empty">
      <Search :size="30" :stroke-width="1.5" class="sp-state-icon" />
      <div class="sp-state-title">{{ emptyTitle }}</div>
      <div class="sp-state-desc">
        <template v-if="st.typeFilter !== 'all'">
          当前页没有符合「{{ st.typeFilter === 'folder' ? '仅文件夹' : '仅文件' }}」的结果
          <template v-if="st.hasMore">，可点击下方「加载更多」继续查找。</template>
          <template v-else>，可切换为「全部」或更换关键词。</template>
        </template>
        <template v-else>
          试试更短的关键词或检查是否有错别字。{{ endpointHint }}
        </template>
      </div>
      <div class="sp-state-actions">
        <button
          v-if="st.typeFilter !== 'all'"
          type="button"
          class="btn btn-sm btn-secondary"
          data-testid="search-reset-filter-btn"
          @click="setFilter('all')"
        >
          查看全部类型
        </button>
        <button
          v-if="st.hasMore"
          type="button"
          class="btn btn-sm btn-primary"
          data-testid="search-empty-load-more-btn"
          :disabled="st.loading || st.loadingMore"
          @click="search.loadMore()"
        >
          <LoaderCircle v-if="st.loadingMore" :size="14" class="spin" />
          加载更多
        </button>
        <button type="button" class="btn btn-sm btn-secondary" @click="onClose">关闭搜索</button>
      </div>
    </div>

    <!-- 结果列表 -->
    <template v-else>
      <div class="sp-list" role="list" data-testid="search-result-list">
        <div
          v-for="item in items"
          :key="item.id"
          class="sp-row"
          role="listitem"
          tabindex="0"
          data-testid="search-result-row"
          :title="item.isDir ? '打开文件夹' : '打开所在目录'"
          @click="openItem(item)"
          @keydown.enter.prevent="openItem(item)"
          @keydown.space.prevent="openItem(item)"
          @contextmenu.prevent="openMenu($event, item)"
        >
          <FileTypeIcon :name="item.name || item.id" :is-dir="item.isDir" :size="18" />
          <div class="sp-main">
            <div class="sp-name-line">
              <span class="sp-name" data-testid="search-result-name">{{ item.name || item.id }}</span>
              <span class="sp-badge" data-testid="search-result-type">
                {{ item.isDir ? '文件夹' : '文件' }}
              </span>
            </div>
            <div class="sp-path" data-testid="search-result-path" :title="locationLabel(item)">
              {{ locationLabel(item) }}
            </div>
          </div>
          <span class="sp-size" data-testid="search-result-size">
            {{ item.isDir ? '—' : fmtSize(item.size) }}
          </span>
          <span class="sp-time" data-testid="search-result-time">
            {{ fmtTime(item.updated) }}
          </span>
          <div class="sp-actions">
            <button
              v-if="item.isDir"
              type="button"
              class="icon-btn-sm sp-action"
              data-testid="search-open-dir-btn"
              title="打开文件夹"
              aria-label="打开文件夹"
              @click.stop="openItem(item)"
            >
              <Search :size="16" :stroke-width="1.75" />
            </button>
            <template v-else>
              <button
                type="button"
                class="icon-btn-sm sp-action"
                data-testid="search-download-btn"
                title="下载"
                aria-label="下载文件"
                @click.stop="download(item)"
              >
                <Download :size="16" :stroke-width="1.75" />
              </button>
              <button
                type="button"
                class="icon-btn-sm sp-action"
                data-testid="search-link-btn"
                title="复制下载直链"
                aria-label="复制下载直链"
                @click.stop="copyDirectLink(item)"
              >
                <Link2 :size="16" :stroke-width="1.75" />
              </button>
            </template>
          </div>
        </div>

        <div
          v-if="st.loadingMore"
          class="sp-loading-more"
          data-testid="search-loading-more"
          aria-live="polite"
        >
          <LoaderCircle :size="16" class="spin" /> 正在加载更多…
        </div>
      </div>

      <footer class="sp-footer">
        <span class="sp-summary" data-testid="search-summary">
          已显示 {{ items.length }} 条
          <template v-if="st.page > 1"> · 第 {{ st.page }} 页</template>
          <template v-if="st.typeFilter !== 'all'"> · 已按「{{ st.typeFilter === 'folder' ? '仅文件夹' : '仅文件' }}」筛选</template>
          <template v-else-if="!st.totalExact"> · 服务端未返回总数，显示数量为累计已加载</template>
        </span>
        <span class="sp-footer-spacer" />
        <button
          v-if="st.hasMore"
          type="button"
          class="btn btn-sm btn-secondary"
          data-testid="search-load-more-btn"
          :disabled="st.loading || st.loadingMore"
          title="加载下一页（Enter 立即搜索）"
          @click="search.loadMore()"
        >
          <LoaderCircle v-if="st.loadingMore" :size="14" class="spin" />
          {{ st.loadingMore ? '加载中…' : '加载更多' }}
        </button>
        <span v-else-if="st.searched" class="sp-end" data-testid="search-end">已加载全部</span>
      </footer>
    </template>

    <p v-if="showInitialLoading" class="sp-footnote">{{ pageSizeLabel }} · {{ endpointHint }}</p>
  </section>
</template>

<style scoped>
.search-panel {
  position: absolute;
  inset: 0;
  z-index: 20;
  background: var(--surface);
  display: flex;
  flex-direction: column;
  min-height: 0;
}
.sp-header {
  display: flex;
  align-items: center;
  gap: var(--space-3);
  padding: var(--space-3) var(--space-4);
  border-bottom: 1px solid var(--border-subtle);
  flex-wrap: wrap;
}
.sp-title {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-width: 0;
  flex: 1 1 auto;
}
.sp-title-icon {
  color: var(--muted);
  flex-shrink: 0;
}
.sp-title-text {
  font-size: var(--text-sm);
  font-weight: 600;
  color: var(--ink);
  white-space: nowrap;
}
.sp-keyword {
  font-size: var(--text-sm);
  color: var(--ink);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  min-width: 0;
  max-width: 320px;
}
.sp-total {
  font-size: var(--text-xs);
  color: var(--muted);
  white-space: nowrap;
}
.sp-filters {
  display: inline-flex;
  background: var(--surface-inset);
  border-radius: var(--radius-sm);
  padding: 2px;
  gap: 2px;
  flex-shrink: 0;
}
.sp-filter-btn {
  border: none;
  background: transparent;
  color: var(--muted);
  font-size: var(--text-xs);
  padding: 4px 10px;
  border-radius: var(--radius-sm);
  cursor: pointer;
  white-space: nowrap;
}
.sp-filter-btn:hover {
  color: var(--ink);
}
.sp-filter-btn.active {
  background: var(--accent);
  color: var(--accent-ink);
}
.sp-close {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 30px;
  height: 30px;
  border: none;
  background: transparent;
  color: var(--muted);
  border-radius: var(--radius-sm);
  cursor: pointer;
  flex-shrink: 0;
}
.sp-close:hover {
  background: var(--surface-inset);
  color: var(--ink);
}
.sp-hint {
  margin: 0;
  padding: var(--space-1) var(--space-4);
  font-size: var(--text-xs);
  color: var(--muted);
  background: var(--surface-inset);
  border-bottom: 1px solid var(--border-subtle);
}
.sp-error-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  padding: var(--space-1) var(--space-4);
  background: var(--danger-bg);
  color: var(--danger-ink);
  font-size: var(--text-xs);
}
.sp-error-text {
  color: var(--danger-ink);
  word-break: break-word;
}
.sp-state {
  flex: 1;
  min-height: 260px;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--space-2);
  padding: var(--space-12) var(--space-6);
  text-align: center;
}
.sp-state-icon {
  color: var(--muted);
}
.sp-state-title {
  font-size: var(--text-lg);
  font-weight: 500;
  color: var(--ink);
  word-break: break-word;
  max-width: 640px;
}
.sp-error-title {
  color: var(--danger-ink);
}
.sp-state-desc {
  font-size: var(--text-xs);
  color: var(--muted);
  max-width: 520px;
  line-height: 1.6;
}
.sp-state-actions {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  margin-top: var(--space-2);
}
.sp-list {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: var(--space-1) 0;
}
.sp-row {
  display: flex;
  align-items: center;
  gap: var(--space-3);
  padding: var(--space-2) var(--space-4);
  min-height: var(--row-h, 44px);
  cursor: pointer;
  outline: none;
}
.sp-row:hover,
.sp-row:focus-visible {
  background: var(--surface-inset);
}
.sp-row:focus-visible {
  box-shadow: inset 0 0 0 2px var(--accent);
}
.sp-main {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.sp-name-line {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-width: 0;
}
.sp-name {
  font-size: var(--text-sm);
  color: var(--ink);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.sp-badge {
  flex-shrink: 0;
  font-size: 11px;
  line-height: 16px;
  padding: 0 6px;
  border-radius: var(--radius-sm);
  background: var(--surface-inset);
  color: var(--muted);
}
.sp-path {
  font-size: var(--text-xs);
  color: var(--muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.sp-size {
  flex: 0 0 88px;
  text-align: right;
  font-size: var(--text-xs);
  color: var(--muted);
  white-space: nowrap;
}
.sp-time {
  flex: 0 0 120px;
  font-size: var(--text-xs);
  color: var(--muted);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.sp-actions {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  flex-shrink: 0;
}
.sp-action {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  border: none;
  background: transparent;
  color: var(--muted);
  border-radius: var(--radius-sm);
  cursor: pointer;
}
.sp-action:hover {
  background: var(--surface-hover, var(--surface-inset));
  color: var(--ink);
}
.sp-loading-more {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-2);
  padding: var(--space-3);
  font-size: var(--text-xs);
  color: var(--muted);
}
.sp-footer {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-4);
  border-top: 1px solid var(--border-subtle);
  font-size: var(--text-xs);
  color: var(--muted);
  flex-shrink: 0;
}
.sp-footer-spacer {
  flex: 1;
}
.sp-summary {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.sp-end {
  white-space: nowrap;
}
.sp-footnote {
  margin: 0;
  padding: var(--space-2) var(--space-4);
  font-size: var(--text-xs);
  color: var(--muted);
  text-align: center;
}
.spin {
  animation: sp-rotate 0.8s linear infinite;
}
@keyframes sp-rotate {
  to {
    transform: rotate(360deg);
  }
}
</style>
