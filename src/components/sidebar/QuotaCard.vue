<script setup lang="ts">
import { computed } from 'vue';
import { ShieldCheck } from '@lucide/vue';
import { useAuthStore } from '../../stores/auth';
import { fmtSize } from '../../utils/format';

const props = defineProps<{ compact?: boolean }>();
const auth = useAuthStore();

const total = computed(() => auth.quota.value?.total || 0);
const used = computed(() => auth.quota.value?.used ?? Math.max(0, total.value - (auth.quota.value?.free || 0)));
const free = computed(() => auth.quota.value?.free ?? Math.max(0, total.value - used.value));
const percent = computed(() => (total.value > 0 ? Math.min(100, Math.round((used.value / total.value) * 100)) : 0));
const barColor = computed(() => (percent.value > 98 ? 'var(--danger)' : percent.value > 90 ? 'var(--warning)' : 'var(--accent)'));
const hasData = computed(() => auth.loggedIn.value && total.value > 0);
const compactLabel = computed(() => `容量：已用 ${fmtSize(used.value)} / ${fmtSize(total.value)}`);
</script>

<template>
  <div
    class="quota-card"
    :class="{ 'quota-compact': compact }"
    data-testid="quota-card"
    :title="compact ? compactLabel : undefined"
  >
    <template v-if="hasData">
      <div class="quota-row">
        <span class="quota-title">云盘空间</span>
        <span class="quota-pct num">{{ percent }}%</span>
      </div>
      <div class="progress-track" role="progressbar" :aria-valuenow="percent" aria-valuemin="0" aria-valuemax="100" aria-label="云盘容量使用率">
        <div class="progress-fill" :style="{ width: `${percent}%`, background: barColor }" />
      </div>
      <div class="quota-detail">已用 {{ fmtSize(used) }} / {{ fmtSize(total) }}</div>
      <div class="quota-free">剩余 {{ fmtSize(free) }}</div>
    </template>
    <template v-else>
      <div class="quota-row">
        <span class="quota-title">云盘空间</span>
      </div>
      <div class="quota-detail">{{ auth.loggedIn.value ? '容量信息暂未获取' : '登录后查看容量' }}</div>
      <div v-if="auth.loggedIn.value" class="progress-track">
        <div class="progress-fill" style="width: 0%" />
      </div>
    </template>
    <div class="dpapi-line" :title="'登录凭据经 Windows DPAPI 加密保存在本机 %APPDATA%\\139PanNext，不上传第三方'">
      <ShieldCheck :size="14" :stroke-width="1.75" class="shield-icon" />
      <span>DPAPI 凭据加密</span>
    </div>
  </div>
</template>

<style scoped>
.quota-card {
  margin: var(--space-2) var(--space-3) var(--space-3);
  padding: var(--space-3);
  border-radius: var(--radius-lg);
  background: var(--surface);
  border: 1px solid var(--border-subtle);
  box-shadow: var(--shadow-card);
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  flex-shrink: 0;
}
.quota-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
}
.quota-title {
  font-size: var(--text-sm);
  font-weight: 500;
  color: var(--ink);
}
.quota-pct {
  font-size: var(--text-xs);
  color: var(--ink-secondary);
}
.quota-detail {
  font-size: var(--text-xs);
  color: var(--ink-secondary);
  font-variant-numeric: tabular-nums;
}
.quota-free {
  font-size: var(--text-xs);
  color: var(--muted);
}
.dpapi-line {
  margin-top: var(--space-1);
  display: flex;
  align-items: center;
  gap: var(--space-1);
  font-size: var(--text-xs);
  color: var(--ink-secondary);
}
.shield-icon {
  color: var(--success);
  flex-shrink: 0;
}
@media (max-height: 700px) {
  .quota-detail,
  .dpapi-line span {
    display: none;
  }
}
</style>
