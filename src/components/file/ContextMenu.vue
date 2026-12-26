<script setup lang="ts">
import { nextTick, onBeforeUnmount, ref, watch } from 'vue';
import { useUiStore, type MenuItemDef } from '../../stores/ui';

const ui = useUiStore();
const menuRef = ref<HTMLElement | null>(null);
const stylePos = ref({ left: '0px', top: '0px' });
const activeIdx = ref(-1);

async function updatePos() {
  await nextTick();
  const el = menuRef.value;
  if (!el || !ui.state.contextMenu.visible) return;
  const mw = el.offsetWidth || 208;
  const mh = el.offsetHeight || 320;
  const { x, y } = ui.state.contextMenu;
  let left = x;
  if (x + mw + 8 > window.innerWidth) left = x - mw;
  left = Math.max(8, Math.min(left, window.innerWidth - mw - 8));
  let top = y;
  if (y + mh + 8 > window.innerHeight) top = y - mh;
  top = Math.max(8, Math.min(top, window.innerHeight - mh - 8));
  stylePos.value = { left: `${left}px`, top: `${top}px` };
}

watch(
  () => [ui.state.contextMenu.visible, ui.state.contextMenu.x, ui.state.contextMenu.y],
  () => {
    if (ui.state.contextMenu.visible) {
      activeIdx.value = -1;
      void updatePos();
    }
  },
);

function close() {
  const returnFocus = ui.state.contextMenu.returnFocus;
  ui.closeContextMenu();
  returnFocus?.focus?.();
}

function runItem(item: MenuItemDef) {
  if (item.disabled || item.header) return;
  const fn = item.onSelect;
  ui.closeContextMenu();
  fn?.();
}

function onDocMouseDown(e: MouseEvent) {
  if (!ui.state.contextMenu.visible) return;
  if (menuRef.value?.contains(e.target as Node)) return;
  ui.closeContextMenu();
}

function onKeydown(e: KeyboardEvent) {
  if (!ui.state.contextMenu.visible) return;
  if (e.key === 'Escape') {
    e.preventDefault();
    e.stopPropagation();
    close();
    return;
  }
  const items = ui.state.contextMenu.items.filter((i) => !i.header && !i.disabled);
  if (!items.length) return;
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    e.preventDefault();
    activeIdx.value = e.key === 'ArrowDown'
      ? (activeIdx.value + 1) % items.length
      : (activeIdx.value - 1 + items.length) % items.length;
    const el = menuRef.value?.querySelectorAll<HTMLElement>('[data-testid="context-menu-item"]:not(:disabled)');
    el?.[activeIdx.value]?.focus();
  } else if (e.key === 'Enter' && activeIdx.value >= 0) {
    e.preventDefault();
    runItem(items[activeIdx.value]);
  }
}

function onBlurClose(e: Event) {
  if ((e as UIEvent).type === 'scroll') {
    const target = e.target as HTMLElement | null;
    if (target && menuRef.value && menuRef.value.contains(target)) return;
  }
  ui.closeContextMenu();
}

if (typeof window !== 'undefined') {
  document.addEventListener('mousedown', onDocMouseDown, true);
  window.addEventListener('keydown', onKeydown, true);
  window.addEventListener('resize', onBlurClose);
  document.addEventListener('scroll', onBlurClose, true);
}

onBeforeUnmount(() => {
  document.removeEventListener('mousedown', onDocMouseDown, true);
  window.removeEventListener('keydown', onKeydown, true);
  window.removeEventListener('resize', onBlurClose);
  document.removeEventListener('scroll', onBlurClose, true);
});
</script>

<template>
  <Teleport to="body">
    <div
      v-if="ui.state.contextMenu.visible"
      ref="menuRef"
      class="context-menu"
      data-testid="context-menu"
      role="menu"
      :style="{ left: stylePos.left, top: stylePos.top, zIndex: 'var(--z-dropdown)' }"
      @contextmenu.prevent
    >
      <template v-for="(item, idx) in ui.state.contextMenu.items" :key="item.id + '-' + idx">
        <div v-if="item.header" class="ctx-header">{{ item.label }}</div>
        <template v-else>
          <div v-if="item.dividerBefore" class="ctx-divider" role="separator" />
          <button
          type="button"
          class="ctx-item"
          :class="{ 'ctx-danger': item.danger, 'ctx-bold': item.bold }"
          data-testid="context-menu-item"
          :data-action="item.id"
          role="menuitem"
          :disabled="item.disabled"
          :title="item.title || (item.disabled ? '当前存储域仅支持浏览与下载' : item.label)"
          @click="runItem(item)"
        >
          <span class="ctx-label">{{ item.label }}</span>
          </button>
        </template>
      </template>
    </div>
  </Teleport>
</template>

<style scoped>
.context-menu {
  position: fixed;
  width: 208px;
  padding: var(--space-1);
  background: var(--surface);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-md);
  box-shadow: var(--shadow-md);
  max-height: calc(100vh - 16px);
  overflow-y: auto;
}
.ctx-header {
  padding: var(--space-1) var(--space-3);
  font-size: var(--text-xs);
  color: var(--muted);
  font-weight: 500;
}
.ctx-divider {
  height: 1px;
  background: var(--border-subtle);
  margin: var(--space-1) 0;
}
.ctx-item {
  width: 100%;
  height: 32px;
  display: flex;
  align-items: center;
  padding: 0 var(--space-3);
  border-radius: var(--radius-sm);
  font-size: var(--text-sm);
  color: var(--ink);
  text-align: left;
}
.ctx-item:hover:not(:disabled) {
  background: var(--surface-hover);
}
.ctx-item:disabled {
  opacity: 0.55;
}
.ctx-bold {
  font-weight: 500;
}
.ctx-danger {
  color: var(--danger-ink);
}
.ctx-danger:hover:not(:disabled) {
  background: var(--danger-bg);
}
.ctx-label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
