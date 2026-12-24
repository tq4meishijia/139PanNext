<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';

const props = defineProps<{
  open: boolean;
  anchor: HTMLElement | null;
  minWidth?: number;
  alignRight?: boolean;
}>();

const emit = defineEmits<{ close: [] }>();

const menuRef = ref<HTMLElement | null>(null);
const pos = ref<{ left: number; top: number; maxHeight: number }>({ left: 0, top: 0, maxHeight: 320 });

function computePosition() {
  if (!props.anchor || !menuRef.value) return;
  const rect = props.anchor.getBoundingClientRect();
  const mw = Math.max(menuRef.value.offsetWidth, props.minWidth || 0);
  const mh = menuRef.value.offsetHeight;
  let left = props.alignRight ? rect.right - mw : rect.left;
  left = Math.min(Math.max(8, left), Math.max(8, window.innerWidth - mw - 8));
  const spaceBelow = window.innerHeight - rect.bottom;
  let top = rect.bottom + 4;
  if (spaceBelow < mh + 16 && rect.top > mh + 16) {
    top = rect.top - mh - 4;
  } else if (spaceBelow < mh + 16) {
    top = Math.max(8, window.innerHeight - mh - 8);
  }
  pos.value = { left, top, maxHeight: Math.max(120, window.innerHeight - top - 8) };
}

function onPointerDown(e: MouseEvent) {
  const target = e.target as Node;
  if (menuRef.value?.contains(target) || props.anchor?.contains(target)) return;
  emit('close');
}

function onKeydown(e: KeyboardEvent) {
  if (e.key === 'Escape') {
    e.stopPropagation();
    emit('close');
    props.anchor?.focus();
  }
}

watch(
  () => props.open,
  async (open) => {
    if (open) {
      await nextTick();
      computePosition();
    }
  },
  { immediate: true },
);

onMounted(() => {
  document.addEventListener('mousedown', onPointerDown, true);
  window.addEventListener('keydown', onKeydown, true);
  window.addEventListener('resize', computePosition);
});

onBeforeUnmount(() => {
  document.removeEventListener('mousedown', onPointerDown, true);
  window.removeEventListener('keydown', onKeydown, true);
  window.removeEventListener('resize', computePosition);
});
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open"
      ref="menuRef"
      class="anchored-menu float-panel"
      role="menu"
      :style="{
        left: `${pos.left}px`,
        top: `${pos.top}px`,
        minWidth: `${minWidth || 160}px`,
        maxHeight: `${pos.maxHeight}px`,
      }"
      @mousedown.stop
    >
      <slot />
    </div>
  </Teleport>
</template>

<style scoped>
.anchored-menu {
  position: fixed;
  z-index: var(--z-dropdown);
  padding: var(--space-1);
  overflow-y: auto;
}
</style>
