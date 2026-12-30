<script setup lang="ts">
import { computed, onMounted } from 'vue';
import { ArrowUpFromLine, Eraser, Pause, Play, Search, Settings, Upload } from '@lucide/vue';
import { useTransferStore, type UploadFilter } from '../../stores/transfers';
import { useSettingsStore } from '../../stores/settings';
import { useFilesStore } from '../../stores/files';
import { useUiStore } from '../../stores/ui';
import { pickUploadFiles } from '../../api/client';
import { fmtBytesPair, fmtSpeed } from '../../utils/format';
import { progressPercent, transferStatusMeta } from '../../utils/downloadMeta';
import FileTypeIcon from '../file/FileTypeIcon.vue';
import StatePlaceholder from '../common/StatePlaceholder.vue';

const transfers = useTransferStore();
const settings = useSettingsStore();
const files = useFilesStore();
const ui = useUiStore();

const filterTabs: { key: UploadFilter; label: string }[] = [
  { key: 'all', label: '全部' },
  { key: 'active', label: '上传中' },
  { key: 'completed', label: '已完成' },
  { key: 'failed', label: '失败' },
];

const counts = computed(() => ({
  all: transfers.state.uploadTasks.length,
  active: transfers.state.uploadTasks.filter((t) => ['queued', 'running', 'paused'].includes(t.status)).length,
  completed: transfers.state.uploadTasks.filter((t) => t.status === 'completed').length,
  failed: transfers.state.uploadTasks.filter((t) => ['failed', 'canceled'].includes(t.status)).length,
}));

const hasPaused = computed(() => transfers.state.uploadTasks.some((t) => t.status === 'paused'));

onMounted(() => {
  void transfers.init();
});

async function chooseUploadFiles() {
  if (!files.canWrite.value) {
    ui.pushToast({ type: 'info', message: '请先在「我的文件」切换到个人云新版并登录后再上传' });
    return;
  }
  try {
    const paths = await pickUploadFiles();
    if (paths.length) await transfers.enqueueUpload(paths, files.currentPath.value);
  } catch {
    ui.pushToast({ type: 'error', message: '无法打开文件选择器' });
  }
}
</script>

<template>
  <section class="upload-page" data-testid="upload-tasks-page" aria-label="上传任务">
    <header class="page-header">
      <div>
        <h2 class="page-title">上传任务</h2>
        <p class="page-subtitle">上传到当前云盘 · 并发与限速可在设置中统一调整</p>
      </div>
      <div class="header-actions">
        <button type="button" class="btn btn-secondary" @click="settings.openDialog()">
          <Settings :size="16" :stroke-width="1.75" /> 上传设置
        </button>
        <button type="button" class="btn btn-primary" :disabled="!files.canWrite.value" title="上传文件到当前个人云目录" @click="chooseUploadFiles">
          <Upload :size="16" :stroke-width="1.75" /> 上传文件
        </button>
      </div>
    </header>

    <div class="filter-bar">
      <div class="seg-filter" role="group" aria-label="上传状态筛选">
        <button
          v-for="f in filterTabs"
          :key="f.key"
          type="button"
          class="filter-seg"
          :class="{ 'filter-active': transfers.state.filter === f.key }"
          :data-filter="f.key"
          @click="transfers.state.filter = f.key"
        >
          {{ f.label }} (<span class="num">{{ counts[f.key] }}</span>)
        </button>
      </div>

      <div class="up-search">
        <Search :size="14" :stroke-width="1.75" class="search-ic" />
        <input v-model="transfers.state.searchQuery" class="up-search-input" placeholder="搜索文件名…" aria-label="搜索上传文件名" />
      </div>

      <div class="filter-right">
        <button type="button" class="btn btn-sm btn-secondary" :disabled="!counts.active" @click="transfers.pauseAll()">
          <Pause :size="14" :stroke-width="1.75" /> 全部暂停
        </button>
        <button type="button" class="btn btn-sm btn-secondary" :disabled="!hasPaused" @click="transfers.resumeAll()">
          <Play :size="14" :stroke-width="1.75" /> 全部恢复
        </button>
        <button type="button" class="btn btn-sm btn-secondary" data-testid="clear-completed-btn" data-scope="uploads" @click="transfers.clearCompleted()">
          <Eraser :size="14" :stroke-width="1.75" /> 清除已完成记录
        </button>
      </div>
    </div>

    <div class="table-area">
      <table class="up-table" role="table" aria-label="上传任务列表">
        <colgroup>
          <col style="width: 36px" />
          <col style="width: auto" />
          <col style="width: 156px" />
          <col style="width: 160px" />
          <col style="width: 96px" />
          <col style="width: 88px" />
          <col style="width: 160px" />
        </colgroup>
        <thead>
          <tr>
            <th style="text-align: center"><input type="checkbox" aria-label="全选上传任务" /></th>
            <th>名称</th>
            <th style="text-align: right">大小</th>
            <th>进度</th>
            <th style="text-align: right">速度</th>
            <th>状态</th>
            <th style="text-align: right">操作</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="t in transfers.filteredTasks.value" :key="t.id" data-testid="transfer-task-row" :data-task-id="t.id" class="up-row">
            <td style="text-align: center"><input type="checkbox" aria-label="选择上传任务" /></td>
            <td class="up-name">
              <div class="up-name-line">
                <FileTypeIcon :name="t.name" :is-dir="false" :size="16" />
                <span class="up-title">{{ t.name }}</span>
              </div>
              <div class="up-sub">远端目录：{{ t.remotePath }}</div>
              <div v-if="t.error && t.status === 'failed'" class="up-err">{{ t.error }}</div>
            </td>
            <td class="num up-size">{{ fmtBytesPair(t.transferredBytes, t.totalBytes) }}</td>
            <td>
              <div class="prog-line">
                <div class="progress-track" style="flex: 1" role="progressbar" :aria-valuenow="progressPercent(t.totalBytes ? t.transferredBytes / t.totalBytes : 0)" aria-valuemin="0" aria-valuemax="100">
                  <div class="progress-fill" :style="{ width: `${progressPercent(t.totalBytes ? t.transferredBytes / t.totalBytes : 0)}%`, background: t.status === 'failed' ? 'var(--danger)' : 'var(--accent)' }" />
                </div>
                <span class="num pct-text">{{ progressPercent(t.totalBytes ? t.transferredBytes / t.totalBytes : 0) }}%</span>
              </div>
            </td>
            <td class="num up-size">{{ t.status === 'running' ? fmtSpeed(t.speedBps) : '—' }}</td>
            <td>
              <span class="st-badge" :style="{ background: transferStatusMeta(t.status).bg, color: transferStatusMeta(t.status).ink }">
                {{ transferStatusMeta(t.status).label }}
              </span>
            </td>
            <td class="up-actions">
              <button
                v-if="t.status === 'running' || t.status === 'queued' || t.status === 'paused'"
                type="button"
                class="btn btn-sm btn-ghost"
                data-testid="task-pause-btn"
                @click="transfers.action(t.status === 'paused' ? 'resume' : 'pause', t.id)"
              >
                {{ t.status === 'paused' ? '继续' : '暂停' }}
              </button>
              <button
                v-if="t.status === 'failed' || t.status === 'canceled'"
                type="button"
                class="btn btn-sm btn-ghost"
                @click="transfers.action('retry', t.id)"
              >
                重试
              </button>
              <button
                v-if="t.status === 'running' || t.status === 'queued' || t.status === 'paused'"
                type="button"
                class="btn btn-sm btn-danger-text"
                data-testid="task-cancel-btn"
                @click="transfers.action('cancel', t.id)"
              >
                取消
              </button>
              <button
                v-if="t.status === 'completed'"
                type="button"
                class="btn btn-sm btn-ghost"
                @click="transfers.clearCompleted()"
              >
                清除记录
              </button>
            </td>
          </tr>
        </tbody>
      </table>

      <StatePlaceholder
        v-if="!transfers.filteredTasks.value.length"
        kind="empty-upload"
        :title="transfers.state.uploadTasks.length ? '没有匹配的上传任务' : '暂无上传任务'"
        :primary-text="transfers.state.uploadTasks.length ? '显示全部任务' : '上传文件'"
        @primary="transfers.state.uploadTasks.length ? (transfers.state.filter = 'all', transfers.state.searchQuery = '') : chooseUploadFiles()"
      />
      <div v-if="!transfers.state.uploadTasks.length" class="empty-icon-hint" aria-hidden="true">
        <ArrowUpFromLine :size="20" :stroke-width="1.75" />
      </div>
    </div>
  </section>
</template>

<style scoped>
.upload-page {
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
}
.page-title {
  margin: 0;
  font-size: var(--text-lg);
  font-weight: 500;
}
.page-subtitle {
  margin: var(--space-1) 0 0;
  font-size: var(--text-xs);
  color: var(--muted);
}
.header-actions {
  display: flex;
  gap: var(--space-2);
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
.up-search {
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
.search-ic { color: var(--muted); }
.up-search-input {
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
  gap: var(--space-1);
}
.table-area {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  position: relative;
}
.table-area {
  margin: 0 var(--space-6) var(--space-4);
  background: var(--surface);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-card);
}
.up-table {
  width: 100%;
  border-collapse: collapse;
  table-layout: fixed;
}
.up-table thead tr {
  position: sticky;
  top: 0;
  z-index: var(--z-sticky);
  background: var(--surface-inset);
  height: 38px;
}
.up-table th {
  font-size: var(--text-xs);
  font-weight: 600;
  color: var(--ink-secondary);
  text-align: left;
  padding: 0 var(--space-2);
  border-bottom: 1px solid var(--border);
}
.up-row {
  border-bottom: 1px solid var(--border-subtle);
}
.up-name {
  padding: var(--space-1) var(--space-2);
  min-width: 0;
}
.up-name-line {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}
.up-title {
  font-size: var(--text-sm);
  color: var(--ink);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.up-sub {
  font-size: var(--text-xs);
  color: var(--muted);
}
.up-err {
  font-size: var(--text-xs);
  color: var(--danger-ink);
}
.up-size {
  text-align: right;
  font-size: var(--text-xs);
  color: var(--ink-secondary);
}
.prog-line {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  padding: 0 var(--space-2);
}
.pct-text {
  font-size: var(--text-xs);
}
.st-badge {
  font-size: var(--text-xs);
  padding: 2px var(--space-1);
  border-radius: var(--radius-sm);
}
.up-actions {
  text-align: right;
  padding-right: var(--space-2);
}
.empty-icon-hint {
  display: none;
}
</style>
