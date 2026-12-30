<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { CloudDownload, Eraser, Link2, Pause, Play, RotateCw, Search, Settings, TriangleAlert } from '@lucide/vue';
import type { DownloadTask, FileItem } from '../../types/api';
import { useDownloadStore, type DownloadFilter } from '../../stores/downloads';
import { useSettingsStore } from '../../stores/settings';
import { cloudApi } from '../../api/cloud';
import { useUiStore } from '../../stores/ui';
import DownloadTaskRow from './DownloadTaskRow.vue';
import AddDownloadUrlDialog from './AddDownloadUrlDialog.vue';
import CloudFilePickerDialog from './CloudFilePickerDialog.vue';
import RemoveDownloadTaskDialog from './RemoveDownloadTaskDialog.vue';
import StatePlaceholder from '../common/StatePlaceholder.vue';

const downloads = useDownloadStore();
const settings = useSettingsStore();
const ui = useUiStore();

const urlDialogOpen = ref(false);
const pickerOpen = ref(false);
const removeTarget = ref<DownloadTask | null>(null);
const removeBusy = ref(false);

const counts = downloads.counts;
const badgeStatus = downloads.badgeStatus;
const showBanner = downloads.showBanner;

const engineBadgeText = computed(() => {
  const st = downloads.state.engineStatus?.state;
  if (downloads.badgeStatus.value === 'error') {
    if (st === 'disconnected') return '连接中断';
    if (st === 'stopped') return '引擎已停止';
    return '连接失败';
  }
  if (st === 'starting') return '正在连接…';
  return '引擎运行中 · aria2';
});

const bannerReason = computed(
  () => downloads.state.engineErrorDetail || downloads.state.engineStatus?.message || '本地下载服务未响应或尚未启动',
);

const restartEmphasis = computed(() => downloads.badgeStatus.value === 'error');
const hasPaused = computed(() => downloads.visibleTasks.value.some((t) => t.status === 'paused'));

const filterTabs: { key: DownloadFilter; label: string }[] = [
  { key: 'all', label: '全部' },
  { key: 'active', label: '下载中' },
  { key: 'complete', label: '已完成' },
  { key: 'error', label: '异常' },
];

onMounted(() => {
  void downloads.init();
  void settings.load();
});

function openRemove(task: DownloadTask) {
  removeTarget.value = task;
}

async function confirmRemove() {
  if (!removeTarget.value || removeBusy.value) return;
  removeBusy.value = true;
  const ok = await downloads.remove(removeTarget.value.gid);
  removeBusy.value = false;
  if (ok) removeTarget.value = null;
}

async function confirmPickerItems(items: FileItem[]) {
  pickerOpen.value = false;
  await downloads.addCloudDownloads(items, null);
}

async function openLocal(task: DownloadTask) {
  try {
    await cloudApi.openLocalPath(task.dir);
  } catch {
    ui.pushToast({ type: 'warning', message: '无法打开本地目录，请确认路径存在' });
  }
}
</script>

<template>
  <section class="download-page" data-testid="download-manager-page" aria-label="下载管理">
    <header class="page-header">
      <div class="page-title-box">
        <h2 class="page-title">下载管理</h2>
        <p class="page-subtitle">内建 aria2 引擎驱动 · 支持断点续传与多线程下载</p>
      </div>
      <div class="header-actions">
        <div
          class="engine-badge"
          data-testid="engine-status-badge"
          :data-status="badgeStatus"
          :data-engine-state="downloads.state.engineStatus?.state || 'unknown'"
          :title="downloads.state.engineStatus?.message || ''"
        >
          <span class="engine-dot" :class="`dot-${badgeStatus}`" />
          <span>{{ engineBadgeText }}</span>
        </div>
        <button
          type="button"
          class="btn"
          :class="restartEmphasis ? 'btn-danger' : 'btn-secondary'"
          data-testid="restart-engine-btn"
          title="重启下载引擎"
          :data-loading="downloads.state.restarting ? 'true' : undefined"
          :disabled="downloads.state.restarting"
          @click="downloads.restartEngine()"
        >
          <RotateCw :size="16" :stroke-width="1.75" :class="{ spin: downloads.state.restarting }" />
          <span>{{ downloads.state.restarting ? '正在重启…' : '重启引擎' }}</span>
        </button>
        <button type="button" class="btn btn-secondary" data-testid="add-cloud-download-btn" @click="pickerOpen = true">
          <CloudDownload :size="16" :stroke-width="1.75" />
          <span>添加云盘文件</span>
        </button>
        <button type="button" class="btn btn-primary" data-testid="add-link-btn" title="添加 HTTP/HTTPS 链接下载任务" @click="urlDialogOpen = true">
          <Link2 :size="16" :stroke-width="1.75" />
          <span>添加链接任务</span>
        </button>
      </div>
    </header>

    <div v-if="showBanner" class="aria2-banner" data-testid="aria2-error-banner" role="alert">
      <TriangleAlert :size="18" :stroke-width="1.75" class="banner-icon" />
      <div class="banner-msg" :title="bannerReason">aria2 引擎连接失败：{{ bannerReason }}</div>
      <div class="banner-actions">
        <button
          type="button"
          class="btn btn-sm btn-danger"
          data-testid="banner-restart-engine-btn"
          :data-loading="downloads.state.restarting ? 'true' : undefined"
          :disabled="downloads.state.restarting"
          @click="downloads.restartEngine()"
        >
          {{ downloads.state.restarting ? '正在重启…' : '重启 aria2 引擎' }}
        </button>
        <button type="button" class="btn btn-sm btn-secondary" data-testid="banner-retry-connect-btn" @click="downloads.retryConnect()">
          重试连接
        </button>
      </div>
    </div>

    <div class="filter-bar">
      <div class="seg-filter" data-testid="download-filter" role="group" aria-label="下载状态筛选">
        <button
          v-for="f in filterTabs"
          :key="f.key"
          type="button"
          class="filter-seg"
          :class="{ 'filter-active': downloads.state.filter === f.key }"
          :data-filter="f.key"
          :aria-pressed="downloads.state.filter === f.key"
          @click="downloads.state.filter = f.key"
        >
          {{ f.label }} (<span class="num">{{ counts[f.key] }}</span>)
        </button>
      </div>

      <div class="dl-search">
        <Search :size="14" :stroke-width="1.75" class="search-ic" />
        <input
          v-model="downloads.state.searchQuery"
          class="dl-search-input"
          data-testid="download-search-input"
          placeholder="搜索任务名…"
          aria-label="搜索下载任务名"
        />
      </div>

      <div class="filter-right">
        <button type="button" class="btn btn-sm btn-secondary" :disabled="!counts.active" @click="downloads.pauseAll()">
          <Pause :size="14" :stroke-width="1.75" /> 全部暂停
        </button>
        <button type="button" class="btn btn-sm btn-secondary" :disabled="!hasPaused" @click="downloads.resumeAll()">
          <Play :size="14" :stroke-width="1.75" /> 全部恢复
        </button>
        <button
          type="button"
          class="btn btn-sm btn-secondary"
          data-testid="clear-completed-btn"
          data-scope="downloads"
          :disabled="!counts.complete"
          @click="downloads.clearCompleted()"
        >
          <Eraser :size="14" :stroke-width="1.75" /> 清除已完成记录
        </button>
        <button type="button" class="btn btn-sm btn-ghost" data-testid="download-settings-btn" @click="settings.openDialog()">
          <Settings :size="14" :stroke-width="1.75" /> 设置
        </button>
      </div>
    </div>

    <div class="table-area">
      <table class="dl-table" role="table" aria-label="下载任务列表">
        <colgroup>
          <col style="width: auto" />
          <col style="width: 156px" />
          <col style="width: 168px" />
          <col style="width: 96px" />
          <col style="width: 88px" />
          <col style="width: 148px" />
        </colgroup>
        <thead>
          <tr>
            <th>名称</th>
            <th style="text-align: right; padding-right: 16px">大小</th>
            <th>进度</th>
            <th style="text-align: right">速度</th>
            <th>状态</th>
            <th style="text-align: right; padding-right: 12px">操作</th>
          </tr>
        </thead>
        <tbody>
          <DownloadTaskRow
            v-for="t in downloads.filteredTasks.value"
            :key="t.gid"
            :task="t"
            @pause="downloads.pause($event)"
            @resume="downloads.resume($event)"
            @retry="downloads.retry($event)"
            @remove="openRemove($event)"
            @open-dir="openLocal($event)"
          />
        </tbody>
      </table>

      <div v-if="downloads.state.loading && !downloads.visibleTasks.value.length" class="loading-state muted-text">
        正在加载下载任务…
      </div>
      <StatePlaceholder
        v-else-if="!downloads.filteredTasks.value.length"
        kind="empty-download"
        :title="downloads.visibleTasks.value.length ? '没有匹配的下载任务' : '暂无下载任务'"
        :description="downloads.visibleTasks.value.length ? '试试调整筛选条件或清空任务名搜索' : undefined"
        :primary-text="downloads.visibleTasks.value.length ? '显示全部任务' : '添加链接任务'"
        @primary="downloads.visibleTasks.value.length ? (downloads.state.filter = 'all', downloads.state.searchQuery = '') : (urlDialogOpen = true)"
      />
    </div>

    <AddDownloadUrlDialog :open="urlDialogOpen" :default-dir="settings.state.settings.defaultDownloadDir" @close="urlDialogOpen = false" />
    <CloudFilePickerDialog :open="pickerOpen" @close="pickerOpen = false" @confirm="confirmPickerItems" />
    <RemoveDownloadTaskDialog :open="!!removeTarget" :task="removeTarget" :busy="removeBusy" @close="removeTarget = null" @confirm="confirmRemove" />
  </section>
</template>

<style scoped>
.download-page {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  background: var(--bg);
}
.page-header {
  min-height: 68px;
  padding: var(--space-2) var(--space-6);
  border-bottom: 1px solid var(--border-subtle);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  flex-wrap: wrap;
}
.page-title {
  margin: 0;
  font-size: var(--text-lg);
  font-weight: 500;
  color: var(--ink);
}
.page-subtitle {
  margin: var(--space-1) 0 0;
  font-size: var(--text-xs);
  color: var(--muted);
}
.header-actions {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}
.engine-badge {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
  padding: var(--space-1) var(--space-2);
  border-radius: var(--radius-sm);
  font-size: var(--text-xs);
  background: var(--success-bg);
  color: var(--success-ink);
}
.engine-badge[data-status="starting"] {
  background: var(--surface-inset);
  color: var(--ink-secondary);
}
.engine-badge[data-status="error"] {
  background: var(--danger-bg);
  color: var(--danger-ink);
}
.engine-dot {
  width: 6px;
  height: 6px;
  border-radius: var(--radius-full);
  background: var(--success);
}
.dot-starting { background: var(--warning); }
.dot-error { background: var(--danger); }
.aria2-banner {
  margin: var(--space-3) var(--space-6) 0;
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-md);
  background: var(--danger-bg);
  color: var(--danger-ink);
  display: flex;
  align-items: center;
  gap: var(--space-2);
}
.banner-icon {
  flex-shrink: 0;
}
.banner-msg {
  flex: 1;
  min-width: 0;
  font-size: var(--text-sm);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.banner-actions {
  display: flex;
  gap: var(--space-2);
  flex-shrink: 0;
}
.filter-bar {
  min-height: 52px;
  padding: var(--space-2) var(--space-6);
  display: flex;
  align-items: center;
  gap: var(--space-3);
  flex-wrap: wrap;
}
.seg-filter {
  display: inline-flex;
  background: var(--surface-inset);
  padding: 2px;
  border-radius: var(--radius-md);
  gap: 2px;
}
.filter-seg {
  height: 28px;
  padding: 0 var(--space-2);
  border-radius: var(--radius-sm);
  font-size: var(--text-xs);
  color: var(--ink-secondary);
  border: 1px solid transparent;
}
.filter-active {
  background: var(--surface);
  border-color: var(--border-subtle);
  color: var(--accent-ink);
  font-weight: 500;
  box-shadow: var(--shadow-card);
}
.dl-search {
  width: 220px;
  height: 30px;
  display: flex;
  align-items: center;
  gap: var(--space-1);
  padding: 0 var(--space-2);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  background: var(--surface);
}
.search-ic {
  color: var(--muted);
}
.dl-search-input {
  flex: 1;
  min-width: 0;
  border: none;
  outline: none;
  background: transparent;
  font-size: var(--text-xs);
  color: var(--ink);
}
.filter-right {
  margin-left: auto;
  display: flex;
  align-items: center;
  gap: var(--space-1);
}
.table-area {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  position: relative;
  margin: 0 var(--space-6) var(--space-4);
  background: var(--surface);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-card);
}
.dl-table {
  width: 100%;
  border-collapse: collapse;
  table-layout: fixed;
}
.dl-table thead tr {
  position: sticky;
  top: 0;
  z-index: var(--z-sticky);
  background: var(--surface-inset);
  height: 38px;
}
.dl-table th {
  font-size: var(--text-xs);
  font-weight: 600;
  color: var(--ink-secondary);
  text-align: left;
  padding: 0 var(--space-2);
  border-bottom: 1px solid var(--border);
}
.loading-state {
  padding: var(--space-6);
  text-align: center;
}
</style>
