<script setup lang="ts">
import { computed } from 'vue';
import {
  ArrowDownToLine,
  ArrowLeftRight,
  ArrowUpFromLine,
  ChevronDown,
  ChevronUp,
  Pause,
  Play,
  RotateCw,
  Settings2,
  X,
} from '@lucide/vue';
import { useTransferStore } from '../../stores/transfers';
import { useDownloadStore } from '../../stores/downloads';
import { useSettingsStore } from '../../stores/settings';
import { useUiStore } from '../../stores/ui';
import { fmtSize, fmtSpeed } from '../../utils/format';
import { progressPercent } from '../../utils/downloadMeta';

const transfers = useTransferStore();
const downloads = useDownloadStore();
const settings = useSettingsStore();
const ui = useUiStore();

const activeUpCount = computed(() => transfers.activeUploads.value);
const activeDlCount = computed(() => downloads.activeCount.value);
const upSpeed = computed(() => transfers.uploadSpeedBps.value);
const dlSpeed = computed(() => downloads.activeSpeedBps.value);

const mirrorItems = computed(() => {
  const ups = transfers.state.uploadTasks.slice(0, 30).map((t) => ({
    key: `up-${t.id}`,
    id: t.id,
    kind: 'upload' as const,
    name: t.name,
    progress: t.totalBytes ? t.transferredBytes / t.totalBytes : 0,
    bytesText: `${fmtSize(t.transferredBytes)} / ${fmtSize(t.totalBytes)}`,
    speed: t.status === 'running' ? fmtSpeed(t.speedBps) : '—',
    status: t.status,
    error: t.error || '',
  }));
  const dls = downloads.visibleTasks.value.slice(0, 30).map((t) => ({
    key: `dl-${t.gid}`,
    id: t.gid,
    kind: 'download' as const,
    name: t.name,
    progress: t.progress || 0,
    bytesText: `${fmtSize(t.completedBytes)} / ${fmtSize(t.totalBytes)}`,
    speed: t.status === 'active' ? fmtSpeed(t.speedBps) : '—',
    status: t.status,
    error: t.errorMessage || '',
  }));
  return [...ups, ...dls];
});
</script>

<template>
  <div class="transfer-dock">
    <div
      v-if="transfers.state.drawerOpen"
      class="transfer-panel"
      data-testid="transfer-panel"
    >
      <div class="panel-scroll">
        <div
          v-for="item in mirrorItems"
          :key="item.key"
          class="t-row"
          data-testid="transfer-task-row"
          :data-task-id="item.id"
        >
          <ArrowUpFromLine v-if="item.kind === 'upload'" :size="16" :stroke-width="1.75" class="t-icon" />
          <ArrowDownToLine v-else :size="16" :stroke-width="1.75" class="t-icon" />
          <span class="t-name" :title="item.name">{{ item.name }}</span>
          <div class="t-prog-wrap">
            <div class="progress-track">
              <div
                class="progress-fill"
                :style="{
                  width: `${progressPercent(item.progress)}%`,
                  background: item.status === 'failed' || item.status === 'error' ? 'var(--danger)' : item.status === 'completed' || item.status === 'complete' ? 'var(--success)' : item.status === 'paused' ? 'var(--warning)' : 'var(--accent)',
                }"
              />
            </div>
          </div>
          <span class="t-bytes num">{{ progressPercent(item.progress) }}% · {{ item.bytesText }}</span>
          <span class="t-speed num">{{ item.speed }}</span>
          <span class="t-status">
            {{ item.kind === 'upload'
              ? ({ queued: '等待中', running: '传输中', paused: '已暂停', completed: '已完成', failed: '失败', canceled: '已取消' } as Record<string, string>)[item.status] || item.status
              : ({ active: '下载中', waiting: '排队中', paused: '已暂停', complete: '已完成', error: '失败', removed: '已移除' } as Record<string, string>)[item.status] || item.status }}
          </span>
          <div class="t-actions">
            <template v-if="item.kind === 'upload'">
              <button
                v-if="['running', 'queued', 'paused'].includes(item.status)"
                type="button"
                class="icon-btn icon-btn-sm"
                data-testid="task-pause-btn"
                :aria-label="item.status === 'paused' ? '继续上传' : '暂停上传'"
                :title="item.status === 'paused' ? '继续' : '暂停'"
                @click="transfers.action(item.status === 'paused' ? 'resume' : 'pause', item.id)"
              >
                <Play v-if="item.status === 'paused'" :size="16" :stroke-width="1.75" />
                <Pause v-else :size="16" :stroke-width="1.75" />
              </button>
              <button
                v-if="item.status === 'failed' || item.status === 'canceled'"
                type="button"
                class="icon-btn icon-btn-sm"
                aria-label="重试上传"
                title="重试"
                @click="transfers.action('retry', item.id)"
              >
                <RotateCw :size="16" :stroke-width="1.75" />
              </button>
              <button
                v-if="['running', 'queued', 'paused'].includes(item.status)"
                type="button"
                class="icon-btn icon-btn-sm"
                data-testid="task-cancel-btn"
                aria-label="取消上传"
                title="取消"
                @click="transfers.action('cancel', item.id)"
              >
                <X :size="16" :stroke-width="1.75" />
              </button>
            </template>
            <template v-else>
              <button
                v-if="item.status === 'active' || item.status === 'paused'"
                type="button"
                class="icon-btn icon-btn-sm"
                :aria-label="item.status === 'paused' ? '恢复下载' : '暂停下载'"
                :title="item.status === 'paused' ? '恢复' : '暂停'"
                @click="item.status === 'paused' ? downloads.resume(item.id) : downloads.pause(item.id)"
              >
                <Play v-if="item.status === 'paused'" :size="16" :stroke-width="1.75" />
                <Pause v-else :size="16" :stroke-width="1.75" />
              </button>
            </template>
          </div>
        </div>
        <div v-if="!mirrorItems.length" class="panel-empty muted-text">当前没有可显示的传输记录</div>
      </div>
      <div class="panel-bottom">
        <button type="button" class="btn btn-sm btn-ghost" data-testid="clear-completed-btn" data-scope="drawer" @click="transfers.clearCompleted()">
          清除已完成上传记录
        </button>
      </div>
    </div>

    <div class="transfer-summary-bar" data-testid="transfer-summary-bar" @click="transfers.toggleDrawer()">
      <div class="sum-left">
        <ArrowLeftRight :size="16" :stroke-width="1.75" class="sum-icon" />
        <span class="sum-text">
          <template v-if="activeUpCount || activeDlCount">上传 {{ activeUpCount }} · 下载 {{ activeDlCount }}</template>
          <template v-else>传输队列为空</template>
        </span>
        <span v-if="upSpeed || dlSpeed" class="sum-speed num">↓ {{ fmtSpeed(dlSpeed) }} · ↑ {{ fmtSpeed(upSpeed) }}</span>
      </div>
      <div class="sum-right" @click.stop>
        <button type="button" class="link-btn" data-testid="go-download-manager" @click="ui.setSection('downloads')">查看全部下载</button>
        <button type="button" class="btn btn-sm btn-ghost" data-testid="transfer-settings-btn" title="下载与传输设置" @click="settings.openDialog()">
          <Settings2 :size="16" :stroke-width="1.75" />
          <span>设置</span>
        </button>
        <button
          type="button"
          class="icon-btn icon-btn-sm"
          data-testid="transfer-drawer-toggle"
          :aria-label="transfers.state.drawerOpen ? '收起传输列表' : '展开传输列表'"
          :title="transfers.state.drawerOpen ? '收起传输列表' : '展开传输列表 (Ctrl+J)'"
          @click="transfers.toggleDrawer()"
        >
          <ChevronDown v-if="transfers.state.drawerOpen" :size="16" :stroke-width="1.75" />
          <ChevronUp v-else :size="16" :stroke-width="1.75" />
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.transfer-dock {
  flex-shrink: 0;
  background: var(--surface);
  border-top: 1px solid var(--border);
}
.transfer-summary-bar {
  height: var(--transfer-summary-h);
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 var(--space-3);
  font-size: var(--text-xs);
  cursor: pointer;
  user-select: none;
}
.transfer-summary-bar:hover {
  background: var(--surface-hover);
}
.sum-left {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  color: var(--ink-secondary);
}
.sum-icon {
  color: var(--accent-ink);
}
.sum-text {
  color: var(--ink);
}
.sum-speed {
  color: var(--muted);
}
.sum-right {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  cursor: default;
}
.link-btn {
  font-size: var(--text-xs);
  color: var(--accent-ink);
  padding: var(--space-1) var(--space-2);
  border-radius: var(--radius-sm);
}
.link-btn:hover {
  background: var(--accent-soft);
}
.transfer-panel {
  height: calc(var(--transfer-panel-h) - var(--transfer-summary-h));
  display: flex;
  flex-direction: column;
  border-bottom: 1px solid var(--border-subtle);
}
.panel-scroll {
  flex: 1;
  overflow-y: auto;
}
.panel-bottom {
  padding: var(--space-1) var(--space-3);
  border-top: 1px solid var(--border-subtle);
  display: flex;
  justify-content: flex-end;
}
.t-row {
  height: 44px;
  display: flex;
  align-items: center;
  gap: var(--space-2);
  padding: 0 var(--space-3);
  border-bottom: 1px solid var(--border-subtle);
  font-size: var(--text-xs);
}
.t-icon { color: var(--accent-ink); flex-shrink: 0; }
.t-name {
  flex: 2;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--ink);
}
.t-prog-wrap { flex: 2; min-width: 60px; }
.t-bytes { width: 168px; text-align: right; color: var(--ink-secondary); font-variant-numeric: tabular-nums; }
.t-speed { width: 80px; text-align: right; color: var(--muted); }
.t-status { width: 52px; color: var(--ink-secondary); }
.t-actions { width: 72px; display: flex; justify-content: flex-end; gap: 2px; }
.panel-empty { padding: var(--space-6); text-align: center; }
@media (max-height: 680px) {
  .transfer-panel { height: min(284px, 42vh); }
}
</style>
