<script setup lang="ts">
import { Ban, UploadCloud } from '@lucide/vue';

defineProps<{
  active: boolean;
  targetPath: string;
  disabled?: boolean;
  disabledReason?: string;
}>();
</script>

<template>
  <div
    v-if="active"
    class="drop-overlay"
    :class="{ disabled }"
    aria-hidden="true"
  >
    <div class="drop-card float-panel">
      <Ban v-if="disabled" :size="32" :stroke-width="1.75" class="drop-icon-muted" />
      <UploadCloud v-else :size="32" :stroke-width="1.75" class="drop-icon-accent" />
      <div class="drop-title">{{ disabled ? '当前无法上传' : '松开鼠标上传到：' }}</div>
      <div class="drop-path" :class="{ 'drop-path-muted': disabled }">
        {{ disabled ? (disabledReason || '当前存储域仅支持浏览与下载（或请先登录）') : (targetPath || '个人云新版 · 根目录') }}
      </div>
    </div>
  </div>
</template>

<style scoped>
.drop-overlay {
  position: fixed;
  inset: 0;
  z-index: var(--z-drag-overlay);
  pointer-events: none;
  background: rgba(15, 108, 189, 0.10);
  border: 2px dashed var(--accent);
  border-radius: var(--radius-lg);
  display: flex;
  align-items: center;
  justify-content: center;
}
[data-theme="dark"] .drop-overlay {
  background: rgba(15, 108, 189, 0.22);
}
.drop-overlay.disabled {
  background: var(--overlay-backdrop);
  border-color: var(--border-strong);
}
.drop-card {
  padding: var(--space-6) var(--space-8);
  box-shadow: var(--shadow-lg);
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--space-2);
  max-width: 70vw;
}
.drop-icon-accent { color: var(--accent); }
.drop-icon-muted { color: var(--muted); }
.drop-title {
  font-size: var(--text-lg);
  font-weight: 500;
  color: var(--ink);
}
.drop-path {
  font-size: var(--text-md);
  color: var(--accent-ink);
  font-weight: 500;
  word-break: break-all;
}
.drop-path-muted { color: var(--muted); font-weight: 400; }
</style>
