<script setup lang="ts">
import { computed } from 'vue';
import { LoaderCircle, PictureInPicture2 } from '@lucide/vue';
import { floatWidgetMain } from './useFloatWidgetMain';
import { useUiStore } from '../../stores/ui';

/**
 * 主窗口工具栏的悬浮窗开关（单一入口）：状态来自 floatWidgetMain 单例（float_get_state + float://state 事件同步）。
 * 后端返回的状态是唯一事实来源：开启/恢复失败时按钮回到真实状态，并用 toast 给出原因。
 */
const ui = useUiStore();
const state = floatWidgetMain.state;

const active = computed(() => state.enabled && state.visible);
const label = computed(() => {
  if (state.busy) return '正在切换悬浮窗…';
  if (state.enabled && state.visible) return '关闭悬浮窗';
  if (state.enabled && !state.visible) return '重新显示悬浮窗';
  return '开启桌面悬浮窗';
});
const testId = 'float-widget-toggle';

async function onClick(): Promise<void> {
  const wasActive = active.value;
  const ok = await floatWidgetMain.toggle();
  if (!ok) {
    ui.pushToast({
      type: 'error',
      message: state.lastError || (wasActive ? '关闭悬浮窗失败' : '开启悬浮窗失败'),
    });
    return;
  }
  // 关闭时状态被后端清掉；开启成功但窗口未能显示（例如无图形环境）时给出明确提示。
  if (!wasActive && state.enabled && !state.visible) {
    ui.pushToast({
      type: 'warning',
      message: state.lastError || '悬浮窗已启用，但当前环境无法显示',
    });
  }
}
</script>

<template>
  <button
    type="button"
    class="icon-btn"
    :class="{ 'icon-btn-active': active }"
    :data-testid="testId"
    :aria-label="label"
    :title="label"
    :aria-pressed="active"
    :aria-busy="state.busy"
    :disabled="state.busy"
    @click="onClick"
  >
    <LoaderCircle v-if="state.busy" :size="20" :stroke-width="1.75" class="float-toggle-spin" />
    <PictureInPicture2 v-else :size="20" :stroke-width="1.75" />
  </button>
</template>

<style scoped>
.float-toggle-spin {
  animation: float-toggle-spin 0.9s linear infinite;
}

@keyframes float-toggle-spin {
  to {
    transform: rotate(360deg);
  }
}

@media (prefers-reduced-motion: reduce) {
  .float-toggle-spin {
    animation: none;
  }
}
</style>
