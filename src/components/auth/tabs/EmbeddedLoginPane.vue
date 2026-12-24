<script setup lang="ts">
import { computed } from 'vue';
import {
  CheckCircle2,
  Circle,
  Globe,
  LoaderCircle,
  MonitorPlay,
  XCircle,
} from '@lucide/vue';
import type { LoginProgress } from '../../../types/api';

const props = defineProps<{
  progress: LoginProgress | null;
  errorMsg: string;
}>();

const emit = defineEmits<{
  start: [];
  cancel: [];
  fallbackExternal: [];
}>();

const running = computed(() => Boolean(props.progress?.running));
const externalMode = computed(() => props.progress?.mode === 'external');

const stageIndex = computed(() => {
  const st = props.progress?.stage;
  if (st === 'opening') return 0;
  if (st === 'waiting_browser' || st === 'capturing') return 1;
  if (st === 'verifying' || st === 'success') return 2;
  return -1;
});

const showSteps = computed(() => Boolean(props.progress && (props.progress.running || props.progress.stage !== 'idle')));
const stepLabels = computed(() => [
  externalMode.value ? '正在拉起外部浏览器…' : '正在启动内嵌登录窗口…',
  externalMode.value ? '已拉起外部浏览器，请在浏览器中完成登录…' : '等待你在窗口中完成扫码或账号验证…',
  '已获取登录凭据，正在加密保存并验证…',
]);

function stepState(i: number): 'done' | 'active' | 'pending' | 'failed' {
  if (props.progress?.done) return 'done';
  if (props.progress && !props.progress.running && props.progress.error && stageIndex.value <= i && stageIndex.value >= 0) {
    return stageIndex.value === i ? 'failed' : i < stageIndex.value ? 'done' : 'pending';
  }
  if (i < stageIndex.value) return 'done';
  if (i === stageIndex.value && running.value) return 'active';
  if (i === stageIndex.value && !running.value && props.progress?.done) return 'done';
  return 'pending';
}
</script>

<template>
  <div class="pane">
    <p class="desc">在应用内打开中国移动云盘官方登录窗口，支持扫码、账号密码和短信验证。登录成功后凭据会自动经 Windows DPAPI 加密保存在本机。</p>
    <p class="sub-note">登录窗口使用独立隔离环境，不会读取你日常浏览器的其他网站数据。</p>

    <button
      v-if="!running"
      type="button"
      class="btn btn-primary open-login-btn"
      data-testid="embedded-login-btn"
      @click="emit('start')"
    >
      <MonitorPlay :size="16" :stroke-width="1.75" />
      <span>打开登录窗口</span>
    </button>
    <button
      v-else
      type="button"
      class="btn btn-secondary open-login-btn"
      data-testid="embedded-cancel-btn"
      @click="emit('cancel')"
    >
      取消登录
    </button>

    <div v-if="showSteps" class="progress-box" aria-live="polite">
      <div v-for="(label, i) in stepLabels" :key="i" class="step-row">
        <CheckCircle2 v-if="stepState(i) === 'done'" :size="16" :stroke-width="1.75" class="step-ok" />
        <LoaderCircle v-else-if="stepState(i) === 'active'" :size="16" :stroke-width="1.75" class="step-run spin" />
        <XCircle v-else-if="stepState(i) === 'failed'" :size="16" :stroke-width="1.75" class="step-err" />
        <Circle v-else :size="16" :stroke-width="1.75" class="step-pending" />
        <div class="step-text">
          <div>{{ label }}</div>
          <div v-if="i === 1" class="step-sub">完成后无需手动复制任何内容，本窗口会自动识别</div>
        </div>
      </div>
      <div v-if="progress?.message" class="progress-msg">{{ progress.message }}</div>
    </div>

    <p v-if="errorMsg" class="error-text">{{ errorMsg }}</p>
    <div v-if="errorMsg && !running" class="retry-row">
      <button type="button" class="btn btn-sm btn-ghost" @click="emit('start')">重试</button>
    </div>

    <div class="fallback-divider" />
    <button type="button" class="fallback-btn" data-testid="embedded-fallback-btn" :disabled="running" @click="emit('fallbackExternal')">
      <Globe :size="14" :stroke-width="1.75" />
      <span>内嵌窗口失败？使用外部浏览器兜底登录</span>
    </button>
    <p class="fallback-note muted-text">兜底方式将拉起系统 Edge/Chrome 独立临时环境，登录成功后会自动关闭，最长等待 300 秒。</p>
  </div>
</template>

<style scoped>
.pane {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}
.desc {
  margin: 0;
  font-size: var(--text-md);
  color: var(--ink-secondary);
  line-height: var(--leading-body);
}
.sub-note {
  margin: 0;
  font-size: var(--text-xs);
  color: var(--muted);
}
.open-login-btn {
  width: 100%;
  height: 38px;
  margin-top: var(--space-1);
}
.progress-box {
  min-height: 96px;
  border-radius: var(--radius-md);
  background: var(--surface-inset);
  padding: var(--space-3);
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}
.step-row {
  display: flex;
  align-items: flex-start;
  gap: var(--space-2);
  font-size: var(--text-sm);
  color: var(--ink);
}
.step-sub {
  font-size: var(--text-xs);
  color: var(--muted);
}
.step-ok { color: var(--success); flex-shrink: 0; }
.step-run { color: var(--accent-ink); flex-shrink: 0; }
.step-err { color: var(--danger); flex-shrink: 0; }
.step-pending { color: var(--muted); flex-shrink: 0; }
.progress-msg {
  font-size: var(--text-xs);
  color: var(--ink-secondary);
}
.fallback-divider {
  height: 1px;
  background: var(--border-subtle);
  margin: var(--space-2) 0;
}
.fallback-btn {
  display: inline-flex;
  align-items: center;
  align-self: flex-start;
  gap: var(--space-1);
  font-size: var(--text-xs);
  color: var(--accent-ink);
  padding: var(--space-1) 0;
}
.fallback-btn:hover:not(:disabled) {
  text-decoration: underline;
}
.fallback-note {
  margin: 0;
}
.retry-row {
  display: flex;
  justify-content: flex-end;
}
</style>
