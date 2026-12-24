<script setup lang="ts">
import { nextTick, onBeforeUnmount, ref, watch } from 'vue';
import { X } from '@lucide/vue';

defineOptions({ inheritAttrs: false });

const props = withDefaults(
  defineProps<{
    open: boolean;
    title: string;
    subtitle?: string;
    width?: number;
    closeOnBackdrop?: boolean;
    closeDisabled?: boolean;
    closeLabel?: string;
  }>(),
  { width: 480, closeOnBackdrop: true, closeDisabled: false, closeLabel: '关闭对话框' },
);

const emit = defineEmits<{ close: [] }>();

const dialogRef = ref<HTMLElement | null>(null);
const titleId = `modal-title-${Math.random().toString(36).slice(2, 8)}`;
let previousFocus: HTMLElement | null = null;

function getFocusable(): HTMLElement[] {
  if (!dialogRef.value) return [];
  const els = dialogRef.value.querySelectorAll<HTMLElement>(
    'button:not(:disabled), [href], input:not(:disabled), textarea:not(:disabled), select:not(:disabled), [tabindex]:not([tabindex="-1"])',
  );
  return Array.from(els).filter((el) => el.offsetParent !== null || el === document.activeElement);
}

function onKeydown(e: KeyboardEvent) {
  if (!props.open) return;
  if (e.key === 'Escape') {
    if (props.closeDisabled) {
      e.preventDefault();
      return;
    }
    e.stopPropagation();
    e.preventDefault();
    emit('close');
    return;
  }
  if (e.key !== 'Tab') return;
  const items = getFocusable();
  if (!items.length) {
    e.preventDefault();
    dialogRef.value?.focus();
    return;
  }
  const first = items[0];
  const last = items[items.length - 1];
  const active = document.activeElement as HTMLElement | null;
  if (e.shiftKey && (active === first || !dialogRef.value?.contains(active))) {
    e.preventDefault();
    last.focus();
  } else if (!e.shiftKey && active === last) {
    e.preventDefault();
    first.focus();
  }
}

watch(
  () => props.open,
  (open) => {
    if (open) {
      previousFocus = document.activeElement as HTMLElement | null;
      document.addEventListener('keydown', onKeydown, true);
      void nextTick(() => {
        const target =
          dialogRef.value?.querySelector<HTMLElement>('[data-autofocus]') ||
          getFocusable()[0] ||
          dialogRef.value;
        target?.focus();
      });
    } else {
      document.removeEventListener('keydown', onKeydown, true);
      previousFocus?.focus?.();
      previousFocus = null;
    }
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  document.removeEventListener('keydown', onKeydown, true);
  previousFocus?.focus?.();
});
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open"
      class="modal-backdrop"
      :style="{ zIndex: 'var(--z-modal-backdrop)' }"
      @mousedown.self="closeOnBackdrop && !closeDisabled && emit('close')"
    >
      <div
        ref="dialogRef"
        v-bind="$attrs"
        class="modal-card"
        role="dialog"
        aria-modal="true"
        :aria-labelledby="titleId"
        tabindex="-1"
        :style="{ width: `min(${width}px, 94vw)`, zIndex: 'var(--z-modal)' }"
      >
        <header class="modal-header">
          <div class="modal-title-wrap">
            <h2 :id="titleId" class="modal-title">{{ title }}</h2>
            <p v-if="subtitle" class="modal-subtitle">{{ subtitle }}</p>
          </div>
          <button
            type="button"
            class="icon-btn"
            :aria-label="closeLabel"
            title="关闭"
            :disabled="closeDisabled"
            @click="emit('close')"
          >
            <X :size="16" :stroke-width="1.75" />
          </button>
        </header>
        <div class="modal-body">
          <slot />
        </div>
        <footer v-if="$slots.footer" class="modal-footer">
          <slot name="footer" />
        </footer>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.modal-backdrop {
  position: fixed;
  inset: 0;
  background: var(--overlay-backdrop);
  display: flex;
  align-items: center;
  justify-content: center;
  padding: var(--space-4);
}
.modal-card {
  background: var(--surface);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-lg);
  max-height: 90vh;
  display: flex;
  flex-direction: column;
  color: var(--ink);
  outline: none;
}
.modal-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--space-3);
  padding: var(--space-4) var(--space-5) var(--space-3);
  border-bottom: 1px solid var(--border-subtle);
}
.modal-title-wrap {
  min-width: 0;
}
.modal-title {
  margin: 0;
  font-size: var(--text-lg);
  font-weight: 500;
  color: var(--ink);
}
.modal-subtitle {
  margin: var(--space-1) 0 0;
  font-size: var(--text-xs);
  color: var(--muted);
}
.modal-body {
  padding: var(--space-4) var(--space-5);
  overflow-y: auto;
  font-size: var(--text-md);
  line-height: var(--leading-body);
}
.modal-footer {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: var(--space-2);
  padding: var(--space-3) var(--space-5);
  border-top: 1px solid var(--border-subtle);
}
</style>
