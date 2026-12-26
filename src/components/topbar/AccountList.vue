<script setup lang="ts">
/**
 * F07：已保存账号列表（纯展示子组件，SSR 可渲染，便于组件测试）。
 * 只展示脱敏账号；当前账号带「当前」标记且不提供切换按钮；其他账号提供「切换/登录」按钮。
 * 移除按钮只发出 remove 事件，由父组件弹出二次确认，本组件不会直接删除。
 */
import { Check } from '@lucide/vue';
import type { AccountSummary } from '../../types/api';

const props = defineProps<{
  accounts: AccountSummary[];
  loggedIn: boolean;
  busyKey: string;
  busy: boolean;
}>();

const emit = defineEmits<{
  (e: 'switch', account: AccountSummary): void;
  (e: 'remove', account: AccountSummary): void;
}>();

function switchLabel(a: AccountSummary): string {
  if (props.busyKey === a.accountKey) return '处理中…';
  return props.loggedIn ? '切换' : '登录';
}
</script>

<template>
  <ul class="account-list">
    <li v-for="a in accounts" :key="a.accountKey" class="account-row" data-testid="account-row">
      <div class="account-main">
        <span class="account-masked">{{ a.accountMasked }}</span>
        <span v-if="a.isCurrent" class="current-badge" data-testid="account-current-badge">
          <Check :size="12" :stroke-width="2.25" />当前
        </span>
        <span v-if="a.hasMailCookies" class="cookie-badge" title="该账号保存了授权的邮箱 Cookie">Mail</span>
      </div>
      <div class="account-actions">
        <button
          v-if="!a.isCurrent"
          type="button"
          class="btn btn-sm btn-secondary account-action-btn"
          role="menuitem"
          :data-testid="`account-switch-${a.accountKey}`"
          :disabled="Boolean(busyKey) || busy"
          :title="`切换到 ${a.accountMasked}（若存在未完成任务会被拒绝）`"
          @click="emit('switch', a)"
        >
          {{ switchLabel(a) }}
        </button>
        <button
          type="button"
          class="btn btn-sm btn-danger-text account-action-btn"
          role="menuitem"
          :data-testid="`account-remove-${a.accountKey}`"
          :disabled="Boolean(busyKey) || busy"
          :title="`移除已保存账号 ${a.accountMasked} 的本机凭据`"
          @click="emit('remove', a)"
        >
          移除
        </button>
      </div>
    </li>
  </ul>
</template>

<style scoped>
.account-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.account-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  padding: 4px var(--space-3);
  border-radius: var(--radius-sm);
}
.account-row:hover {
  background: var(--surface-hover);
}
.account-main {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}
.account-masked {
  font-size: var(--text-sm);
  color: var(--ink);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.current-badge,
.cookie-badge {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  height: 18px;
  padding: 0 6px;
  border-radius: var(--radius-full, 999px);
  font-size: 11px;
  white-space: nowrap;
}
.current-badge {
  background: var(--accent-soft);
  color: var(--accent-ink);
}
.cookie-badge {
  border: 1px solid var(--border);
  color: var(--muted);
}
.account-actions {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  flex-shrink: 0;
}
.account-action-btn {
  height: 26px;
  padding: 0 8px;
  font-size: var(--text-xs, 12px);
}
</style>
