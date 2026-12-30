<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { useUiStore } from '../stores/ui';
import { useAuthStore } from '../stores/auth';
import { useFilesStore, DOMAIN_LABELS } from '../stores/files';
import { useDownloadStore } from '../stores/downloads';
import { useTransferStore } from '../stores/transfers';
import { authApi } from '../api/auth';
import { summarizeTransferProgress } from '../utils/transferProgress';
import PreventSleepIndicator from '../features/prevent-sleep/PreventSleepIndicator.vue';
import pkg from '../../package.json';

const ui = useUiStore();
const auth = useAuthStore();
const files = useFilesStore();
const downloads = useDownloadStore();
const transfers = useTransferStore();

const version = ref(pkg.version || '0.1.0');

onMounted(async () => {
  try {
    version.value = await authApi.appVersion();
  } catch {
    version.value = pkg.version || '0.1.0';
  }
});

const countText = computed(() => {
  if (ui.state.activeSection === 'downloads') return `共 ${downloads.visibleTasks.value.length} 个下载任务`;
  if (ui.state.activeSection === 'uploads') return `共 ${transfers.state.uploadTasks.length} 个上传任务`;
  const total = files.isShareView.value ? files.state.share.items.length : files.state.items.length;
  if (files.state.searchQuery.trim()) return `显示 ${files.displayItems.value.length} / 共 ${total} 项`;
  return `共 ${total} 项`;
});

const hostShort = computed(() => {
  const h = auth.state.status?.personalHost || '';
  if (!h) return '默认节点';
  return h.replace(/^https?:\/\//, '').split('/')[0].split('.').slice(0, 3).join('.');
});

const domainLabel = computed(() => DOMAIN_LABELS[files.state.domain]);

// 与任务栏进度同口径：上传+下载按总字节合并，空闲时返回 null 不占位。
const transferSummary = computed(() =>
  summarizeTransferProgress(transfers.state.uploadTasks, downloads.state.tasks),
);
</script>

<template>
  <footer class="status-bar">
    <div class="sb-left">
      <span>{{ countText }}</span>
      <span v-if="files.state.selectedIds.length" class="sb-selected">· 已选 {{ files.state.selectedIds.length }} 项</span>
      <span class="sb-sep">|</span>
      <span :title="auth.state.status?.personalHost || domainLabel">{{ domainLabel }} · {{ hostShort }}</span>
      <template v-if="transferSummary.label">
        <span class="sb-sep">|</span>
        <span class="sb-transfer" data-testid="statusbar-transfer-progress">{{ transferSummary.label }}</span>
      </template>
    </div>
    <div class="sb-right">
      <PreventSleepIndicator />
      <button type="button" class="sb-login-btn" @click="auth.openLoginDialog()">
        <span class="sb-dot" :class="{ online: auth.loggedIn.value }" />
        <span>{{ auth.loggedIn.value ? `已登录 ${auth.accountMasked.value}` : '未登录' }}</span>
      </button>
      <span class="sb-sep">|</span>
      <span class="sb-ver">v{{ version }}</span>
    </div>
  </footer>
</template>

<style scoped>
.status-bar {
  height: var(--statusbar-h);
  flex-shrink: 0;
  background: var(--surface-inset);
  border-top: 1px solid var(--border-subtle);
  padding: 0 var(--space-3);
  font-size: var(--text-xs);
  color: var(--muted);
  display: flex;
  align-items: center;
  justify-content: space-between;
}
.sb-login-btn {
  padding: 0 6px;
  height: 22px;
  border-radius: var(--radius-sm);
}
.sb-login-btn:hover {
  background: var(--surface-hover);
}
.sb-left,
.sb-right {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}
.sb-selected {
  color: var(--accent-ink);
}
.sb-transfer {
  color: var(--ink-secondary);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}
.sb-sep {
  color: var(--border-strong);
}
.sb-login-btn {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
  font-size: var(--text-xs);
  color: var(--ink-secondary);
}
.sb-dot {
  width: 6px;
  height: 6px;
  border-radius: var(--radius-full);
  background: var(--muted);
}
.sb-dot.online {
  background: var(--success);
}
</style>
