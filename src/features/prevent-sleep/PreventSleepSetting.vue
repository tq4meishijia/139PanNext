<script setup lang="ts">
import { computed, onMounted } from 'vue';
import { usePreventSleepStore } from './store';

/**
 * F21 设置项：传输时阻止休眠（默认开启，持久化到 settings.json 的 prevent_sleep）。
 * 这是即时生效的独立开关，不进 TransferSettingsDialog 的表单快照/「保存」草稿逻辑，避免与并发/路径/限速的脏检查相互干扰。
 */
const store = usePreventSleepStore();

const status = computed(() => store.state.status);
const enabled = computed(() => status.value?.enabled ?? true);
const canToggle = computed(() => status.value !== null && store.state.loaded);

const summary = computed(() => {
  const s = status.value;
  if (!s) {
    if (store.state.error) return '无法读取阻止休眠状态';
    return '正在读取阻止休眠状态…';
  }
  if (!s.enabled) return '已关闭：传输期间不会阻止系统空闲睡眠';
  if (!s.supported) return '已开启：当前系统不支持，仅 Windows 生效';
  if (s.inhibiting) return s.reason || '传输中已阻止系统空闲睡眠';
  if (s.desired) return s.reason || '正在阻止系统睡眠…';
  return '已开启：有活动传输时将阻止系统空闲睡眠';
});

const errorText = computed(() => store.state.error || status.value?.lastError || '');

onMounted(() => {
  void store.refresh();
});
</script>

<template>
  <section class="prevent-sleep-setting" data-testid="prevent-sleep-setting">
    <div class="ps-row">
      <div class="ps-text">
        <div id="prevent-sleep-title" class="ps-title">传输时阻止休眠</div>
        <p class="ps-desc">
          上传（排队/传输中）或下载（等待/运行中）进行时阻止系统空闲睡眠；不会保持屏幕常亮。全部暂停、完成或退出时恢复。
        </p>
      </div>
      <button
        type="button"
        role="switch"
        class="ps-switch"
        :class="{ on: enabled }"
        :aria-checked="enabled ? 'true' : 'false'"
        aria-labelledby="prevent-sleep-title"
        data-testid="prevent-sleep-switch"
        :disabled="!canToggle || store.state.saving"
        @click="store.setEnabled(!enabled)"
      >
        <span class="ps-knob" aria-hidden="true" />
      </button>
    </div>
    <p class="ps-note" :class="{ 'ps-note-ok': status?.inhibiting }" data-testid="prevent-sleep-summary">
      {{ summary }}
    </p>
    <p v-if="status && !status.supported" class="ps-note ps-note-warn" data-testid="prevent-sleep-unsupported">
      当前系统不支持阻止空闲睡眠（仅 Windows 生效）。
    </p>
    <p v-if="errorText" class="ps-note ps-note-error" role="alert" data-testid="prevent-sleep-error">{{ errorText }}</p>
  </section>
</template>

<style scoped>
.prevent-sleep-setting {
  margin-top: var(--space-3);
  padding-top: var(--space-3);
  border-top: 1px solid var(--border-subtle);
}
.ps-row {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--space-3);
}
.ps-text {
  min-width: 0;
}
.ps-title {
  font-size: var(--text-sm);
  font-weight: 600;
  color: var(--ink);
}
.ps-desc {
  margin: var(--space-1) 0 0;
  font-size: var(--text-xs);
  line-height: 1.5;
  color: var(--muted);
}
.ps-switch {
  position: relative;
  flex-shrink: 0;
  width: 36px;
  height: 20px;
  margin-top: 2px;
  padding: 0;
  border-radius: var(--radius-full);
  border: 1px solid var(--border-strong);
  background: var(--surface);
  cursor: pointer;
  transition: background-color 0.15s ease, border-color 0.15s ease;
}
.ps-switch.on {
  background: var(--accent);
  border-color: var(--accent);
}
.ps-switch:disabled {
  opacity: 0.55;
  cursor: default;
}
.ps-switch:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
}
.ps-knob {
  position: absolute;
  top: 2px;
  left: 2px;
  width: 14px;
  height: 14px;
  border-radius: var(--radius-full);
  background: #fff;
  box-shadow: 0 1px 2px rgb(0 0 0 / 25%);
  transition: transform 0.15s ease;
}
.ps-switch.on .ps-knob {
  transform: translateX(16px);
}
.ps-note {
  margin: var(--space-2) 0 0;
  font-size: var(--text-xs);
  line-height: 1.5;
  color: var(--muted);
}
.ps-note-ok {
  color: var(--success-ink);
}
.ps-note-warn {
  color: var(--warning-ink);
}
.ps-note-error {
  color: var(--danger-ink);
}
</style>
