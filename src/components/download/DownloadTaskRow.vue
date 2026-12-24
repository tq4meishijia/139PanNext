<script setup lang="ts">
import { computed } from 'vue';
import type { DownloadTask } from '../../types/api';
import { fmtBytesPair, fmtSpeed } from '../../utils/format';
import { downloadErrorText, downloadStatusMeta, progressPercent } from '../../utils/downloadMeta';
import FileTypeIcon from '../file/FileTypeIcon.vue';

const props = defineProps<{ task: DownloadTask }>();

const emit = defineEmits<{
  pause: [gid: string];
  resume: [gid: string];
  retry: [gid: string];
  remove: [task: DownloadTask];
  openDir: [task: DownloadTask];
}>();

const meta = computed(() => downloadStatusMeta(props.task.status));
const pct = computed(() => progressPercent(props.task.progress));
const errText = computed(() =>
  props.task.status === 'error' ? downloadErrorText(props.task.errorCode, props.task.errorMessage) : '',
);
const barColor = computed(() => {
  if (props.task.status === 'error') return 'var(--danger)';
  if (props.task.status === 'complete') return 'var(--success)';
  return 'var(--accent)';
});
const fullLocalPath = computed(() => `${props.task.dir || ''}\\${props.task.out || props.task.name}`);
</script>

<template>
  <tr
    class="dl-row"
    data-testid="download-task-row"
    :data-gid="task.gid"
    :data-name="task.name"
  >
    <td class="dl-check">
      <input type="checkbox" class="row-cb" aria-label="选择任务" :value="task.gid" />
    </td>
    <td class="dl-name" data-testid="download-task-name" :title="task.remotePath ? `${fullLocalPath}（云盘：${task.remotePath}）` : fullLocalPath">
      <div class="name-line">
        <FileTypeIcon :name="task.name || task.out" :is-dir="false" :size="16" />
        <span class="task-name">{{ task.name || task.out }}</span>
      </div>
      <div class="name-sub">{{ task.dir }}</div>
    </td>
    <td class="dl-size num" data-testid="download-task-size">
      {{ fmtBytesPair(task.completedBytes, task.totalBytes) }}
    </td>
    <td class="dl-progress" data-testid="download-task-progress">
      <div class="prog-line">
        <div
          class="progress-track prog-track"
          role="progressbar"
          :aria-valuenow="pct"
          aria-valuemin="0"
          aria-valuemax="100"
          :aria-label="`${task.name} 下载进度`"
        >
          <div class="progress-fill" :style="{ width: `${pct}%`, background: barColor }" />
        </div>
        <span class="prog-pct num">{{ pct }}%</span>
      </div>
      <div v-if="errText" class="err-summary" :title="`错误码 ${task.errorCode || '未知'}`">{{ errText }}</div>
    </td>
    <td class="dl-speed num" data-testid="download-task-speed">
      {{ task.status === 'active' ? fmtSpeed(task.speedBps) : '—' }}
    </td>
    <td class="dl-status" data-testid="download-task-status" :data-status="task.status">
      <span
        class="status-badge"
        :style="{ background: meta.bg, color: meta.ink, borderColor: task.status === 'waiting' ? 'var(--border)' : 'transparent' }"
      >
        {{ meta.label }}
      </span>
    </td>
    <td class="dl-actions">
      <button
        v-if="task.status === 'active' || task.status === 'waiting'"
        type="button"
        class="btn btn-sm btn-ghost"
        data-testid="download-task-pause-btn"
        :data-gid="task.gid"
        title="暂停任务"
        @click="emit('pause', task.gid)"
      >
        暂停
      </button>
      <button
        v-if="task.status === 'paused'"
        type="button"
        class="btn btn-sm btn-ghost"
        data-testid="download-task-resume-btn"
        :data-gid="task.gid"
        title="恢复下载"
        @click="emit('resume', task.gid)"
      >
        恢复
      </button>
      <button
        v-if="task.status === 'error'"
        type="button"
        class="btn btn-sm btn-ghost retry-btn"
        data-testid="download-task-retry-btn"
        :data-gid="task.gid"
        title="重新换取直链并断点续传"
        @click="emit('retry', task.gid)"
      >
        重试
      </button>
      <button
        v-if="task.status === 'complete'"
        type="button"
        class="btn btn-sm btn-ghost"
        title="在资源管理器中打开所在文件夹"
        @click="emit('openDir', task)"
      >
        打开
      </button>
      <button
        v-if="task.status !== 'removed'"
        type="button"
        class="btn btn-sm btn-danger-text"
        data-testid="download-task-delete-btn"
        :data-gid="task.gid"
        title="移除下载任务记录（保留本地文件）"
        @click="emit('remove', task)"
      >
        删除
      </button>
    </td>
  </tr>
</template>

<style scoped>
.dl-row {
  height: var(--row-h);
  border-bottom: 1px solid var(--border-subtle);
  background: transparent;
}
.dl-row:hover {
  background: var(--surface-hover);
}
.dl-check {
  text-align: center;
}
.row-cb {
  accent-color: var(--accent);
  width: 14px;
  height: 14px;
}
.dl-name {
  min-width: 0;
  padding: var(--space-1) var(--space-2);
}
.name-line {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-width: 0;
}
.task-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: var(--text-sm);
  color: var(--ink);
}
.name-sub {
  font-size: var(--text-xs);
  color: var(--muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  margin-top: 2px;
}
.dl-size {
  text-align: right;
  padding-right: var(--space-4);
  font-size: var(--text-xs);
  color: var(--ink-secondary);
  white-space: nowrap;
}
.dl-progress {
  padding: var(--space-1) var(--space-2);
}
.prog-line {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}
.prog-track {
  flex: 1;
  max-width: 108px;
}
.prog-pct {
  font-size: var(--text-xs);
  color: var(--ink-secondary);
}
.err-summary {
  font-size: var(--text-xs);
  color: var(--danger-ink);
  margin-top: 2px;
  max-width: 160px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.dl-speed {
  text-align: right;
  font-size: var(--text-xs);
  color: var(--ink-secondary);
  padding-right: var(--space-2);
}
.status-badge {
  display: inline-block;
  border-radius: var(--radius-sm);
  padding: 2px var(--space-1);
  font-size: var(--text-xs);
  border: 1px solid transparent;
  white-space: nowrap;
}
.dl-actions {
  text-align: right;
  padding-right: var(--space-2);
  white-space: nowrap;
}
.retry-btn {
  color: var(--accent-ink);
}
</style>
