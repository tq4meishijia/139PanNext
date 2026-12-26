<script setup lang="ts">
import { LoaderCircle, X } from '@lucide/vue';
import { useFilesStore } from '../../stores/files';

const files = useFilesStore();
</script>

<template>
  <!-- 文件夹打包下载：服务端生成 ZIP 期间的进行中提示（可取消等待；完成后自动进入 aria2 下载队列） -->
  <div v-if="files.state.archiveJobs.length" class="archive-banners">
    <div
      v-for="job in files.state.archiveJobs"
      :key="job.requestId"
      class="archive-banner"
      data-testid="archive-progress"
      role="status"
      aria-live="polite"
    >
      <LoaderCircle :size="15" :stroke-width="1.75" class="archive-spin" />
      <span class="archive-text">
        正在打包 <strong class="archive-name">{{ job.label }}</strong
        >：139 服务端正在生成 ZIP，完成后自动交给 aria2 下载…
      </span>
      <button
        type="button"
        class="btn btn-sm btn-ghost archive-cancel"
        data-testid="archive-cancel-btn"
        :disabled="job.stage === 'canceling'"
        title="取消等待服务端打包（不会删除云盘或本地文件）"
        @click="files.cancelArchive(job.requestId)"
      >
        <X :size="14" :stroke-width="1.75" />
        <span>{{ job.stage === 'canceling' ? '正在取消…' : '取消打包' }}</span>
      </button>
    </div>
  </div>
</template>

<style scoped>
.archive-banners {
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
  padding: var(--space-1) var(--space-4) 0;
}
.archive-banner {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-height: 34px;
  padding: var(--space-1) var(--space-2) var(--space-1) var(--space-3);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  background: var(--accent-soft);
  color: var(--ink);
  font-size: var(--text-xs);
}
.archive-spin {
  flex-shrink: 0;
  color: var(--accent);
  animation: archive-spin 1s linear infinite;
}
.archive-text {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.archive-name {
  font-weight: 500;
}
.archive-cancel {
  flex-shrink: 0;
}
@keyframes archive-spin {
  to {
    transform: rotate(360deg);
  }
}
</style>
