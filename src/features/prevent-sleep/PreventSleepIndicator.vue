<script setup lang="ts">
import { onMounted } from 'vue';
import { indicatorLabel, indicatorTitle, indicatorTone, shouldShowIndicator } from './logic';
import { usePreventSleepStore } from './store';

/**
 * F21 状态栏小组件：仅在“确实在阻止系统空闲睡眠”或“本应阻止但尚未生效/失败”时出现。
 * 订阅与查询由模块级 store 统一管理（幂等），挂载到常驻的 StatusBar 上，因此不随设置弹窗/传输面板开合失效。
 */
const store = usePreventSleepStore();

onMounted(() => {
  void store.start();
});
</script>

<template>
  <span
    v-if="store.state.status && shouldShowIndicator(store.state.status)"
    class="prevent-sleep-indicator"
    :class="`tone-${indicatorTone(store.state.status)}`"
    :data-tone="indicatorTone(store.state.status)"
    role="status"
    aria-live="polite"
    :title="indicatorTitle(store.state.status)"
    data-testid="prevent-sleep-indicator"
  >
    <span class="ps-dot" aria-hidden="true" />
    <span class="ps-label">{{ indicatorLabel(store.state.status) }}</span>
  </span>
</template>

<style scoped>
.prevent-sleep-indicator {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
  min-width: 0;
  font-size: var(--text-xs);
  line-height: 1.2;
}
.ps-dot {
  width: 6px;
  height: 6px;
  flex-shrink: 0;
  border-radius: var(--radius-full);
  background: currentColor;
}
.ps-label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.tone-inhibiting {
  color: var(--success-ink);
}
.tone-pending {
  color: var(--warning-ink);
}
.tone-error {
  color: var(--danger-ink);
}
</style>
