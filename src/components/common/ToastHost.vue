<script setup lang="ts">
import { CircleAlert, CircleCheck, Info, TriangleAlert, X } from '@lucide/vue';
import { useUiStore } from '../../stores/ui';
import { useSettingsStore } from '../../stores/settings';

const ui = useUiStore();
const settings = useSettingsStore();

function iconFor(type: string) {
  if (type === 'success') return CircleCheck;
  if (type === 'error') return CircleAlert;
  if (type === 'warning') return TriangleAlert;
  return Info;
}

function runAction(key?: string) {
  if (key === 'open-downloads') ui.setSection('downloads');
  else if (key === 'open-settings') settings.openDialog();
}
</script>

<template>
  <div
    class="toast-host"
    data-testid="toast-container"
    role="region"
    aria-label="通知消息"
  >
    <div
      v-for="t in ui.state.toasts"
      :key="t.id"
      class="toast-card"
      :class="`toast-${t.type}`"
      data-testid="toast-item"
      :data-type="t.type"
      :role="t.type === 'error' ? 'alert' : 'status'"
      @mouseenter="ui.pauseToastTimer(t.id)"
      @mouseleave="ui.resumeToastTimer(t.id)"
    >
      <div class="toast-main">
        <component
          :is="iconFor(t.type)"
          :size="16"
          :stroke-width="1.75"
          class="toast-icon"
        />
        <div class="toast-text">
          <div class="toast-msg">{{ t.message }}<template v-if="t.count > 1">（{{ t.count }}）</template></div>
          <details v-if="t.details && t.details.length" class="toast-details">
            <summary>查看失败明细（{{ t.details.length }}）</summary>
            <ul>
              <li v-for="(d, idx) in t.details" :key="idx">
                <span class="detail-path">{{ d.path }}</span>：{{ d.reason }}
              </li>
            </ul>
          </details>
          <div v-if="t.actionLabel" class="toast-action-row">
            <button type="button" class="btn btn-sm btn-ghost" @click="runAction(t.actionKey)">
              {{ t.actionLabel }}
            </button>
          </div>
        </div>
        <button
          type="button"
          class="icon-btn icon-btn-sm toast-close"
          aria-label="关闭通知"
          title="关闭通知"
          @click="ui.dismissToast(t.id)"
        >
          <X :size="16" :stroke-width="1.75" />
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.toast-host {
  position: fixed;
  bottom: 40px;
  right: 16px;
  width: min(360px, 90vw);
  z-index: var(--z-toast);
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  pointer-events: none;
}
.toast-card {
  pointer-events: auto;
  position: relative;
  background: var(--surface);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-md);
  padding: 12px 12px 12px 16px;
  overflow: hidden;
}
.toast-card::before {
  content: '';
  position: absolute;
  left: 0;
  top: 0;
  bottom: 0;
  width: 3px;
  background: var(--accent);
}
.toast-success::before { background: var(--success); }
.toast-error::before { background: var(--danger); }
.toast-warning::before { background: var(--warning); }
.toast-main {
  display: flex;
  align-items: flex-start;
  gap: var(--space-2);
}
.toast-icon {
  flex-shrink: 0;
  margin-top: 2px;
}
.toast-success .toast-icon { color: var(--success-ink); }
.toast-error .toast-icon { color: var(--danger-ink); }
.toast-warning .toast-icon { color: var(--warning-ink); }
.toast-info .toast-icon { color: var(--info-ink); }
.toast-text {
  flex: 1;
  min-width: 0;
}
.toast-msg {
  font-size: var(--text-sm);
  color: var(--ink);
  line-height: var(--leading-body);
  word-break: break-word;
}
.toast-details {
  margin-top: var(--space-1);
  font-size: var(--text-xs);
  color: var(--ink-secondary);
}
.toast-details summary {
  cursor: pointer;
  color: var(--accent-ink);
}
.toast-details ul {
  margin: var(--space-1) 0 0;
  padding-left: var(--space-4);
  max-height: 120px;
  overflow-y: auto;
}
.detail-path {
  font-weight: 500;
  word-break: break-all;
}
.toast-close {
  color: var(--muted);
}
</style>
