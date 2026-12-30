<script setup lang="ts">
import { ref } from 'vue';
import { AppWindow, Plus, X } from '@lucide/vue';
import { useTabsStore, type TabItem } from './tabStore';
import { useUiStore } from '../../stores/ui';
import { crossWindowDragApi } from '../../api/crossWindowDrag';
import { parseIpcError } from '../../utils/error';

const tabs = useTabsStore();
const ui = useUiStore();
const dragFromIndex = ref<number | null>(null);
const dragOverIndex = ref<number | null>(null);

function onActivate(id: string) {
  if (id === tabs.state.activeId) return;
  void tabs.activateTab(id);
}

function onClose(id: string) {
  void tabs.closeTab(id);
}

function onAuxClose(e: MouseEvent, id: string) {
  if (e.button !== 1) return;
  e.preventDefault();
  if (tabs.state.tabs.length > 1) void tabs.closeTab(id);
}

function onMove(tab: TabItem, delta: number) {
  const from = tabs.state.tabs.findIndex((t) => t.id === tab.id);
  tabs.moveTab(tab.id, from + delta);
}

function onTabDragStart(index: number, e: DragEvent) {
  dragFromIndex.value = index;
  if (e.dataTransfer) {
    e.dataTransfer.effectAllowed = 'move';
    e.dataTransfer.setData('text/x-tab-reorder', String(index));
  }
}

function onTabDragOver(index: number, e: DragEvent) {
  // 仅接受标签栏内部的排序拖拽，不接受外部文件拖入（文件上传由原生 drag-drop 处理）。
  if (dragFromIndex.value === null) return;
  e.preventDefault();
  if (e.dataTransfer) e.dataTransfer.dropEffect = 'move';
  dragOverIndex.value = index;
}

function onTabDrop(index: number, e: DragEvent) {
  e.preventDefault();
  e.stopPropagation();
  const from = dragFromIndex.value;
  dragFromIndex.value = null;
  dragOverIndex.value = null;
  if (from === null) return;
  const tab = tabs.state.tabs[from];
  if (tab) tabs.moveTab(tab.id, index);
}

function onTabDragEnd() {
  dragFromIndex.value = null;
  dragOverIndex.value = null;
}

async function openNewWindow() {
  try {
    await crossWindowDragApi.openWorkspaceWindow();
  } catch (e) {
    ui.pushToast({ type: 'error', message: `新建窗口失败：${parseIpcError(e).message}` });
  }
}
</script>

<template>
  <nav class="tab-bar" role="tablist" aria-label="工作区标签页" data-testid="workspace-tabbar">
    <div class="tab-strip">
      <div
        v-for="(tab, i) in tabs.state.tabs"
        :key="tab.id"
        class="tab-item"
        :class="{
          'tab-active': tab.id === tabs.state.activeId,
          'tab-drop-target': dragOverIndex === i && dragFromIndex !== null && dragFromIndex !== i,
        }"
        role="tab"
        :aria-selected="tab.id === tabs.state.activeId"
        :tabindex="tab.id === tabs.state.activeId ? 0 : -1"
        data-testid="workspace-tab"
        :data-tab-id="tab.id"
        :title="`${tab.title}（Ctrl+点击标签可切换）`"
        draggable="true"
        @click="onActivate(tab.id)"
        @auxclick="onAuxClose($event, tab.id)"
        @keydown.enter.prevent="onActivate(tab.id)"
        @keydown.space.prevent="onActivate(tab.id)"
        @dragstart="onTabDragStart(i, $event)"
        @dragover="onTabDragOver(i, $event)"
        @drop="onTabDrop(i, $event)"
        @dragend="onTabDragEnd"
      >
        <span class="tab-dot" aria-hidden="true" />
        <span class="tab-title">{{ tab.title }}</span>
        <span class="tab-moves" @click.stop>
          <button
            type="button"
            class="tab-move"
            data-testid="tab-move-left"
            :disabled="i === 0"
            :aria-label="`向左移动标签页 ${tab.title}`"
            title="向左移动标签"
            tabindex="-1"
            @click="onMove(tab, -1)"
          >‹</button>
          <button
            type="button"
            class="tab-move"
            data-testid="tab-move-right"
            :disabled="i === tabs.state.tabs.length - 1"
            :aria-label="`向右移动标签页 ${tab.title}`"
            title="向右移动标签"
            tabindex="-1"
            @click="onMove(tab, 1)"
          >›</button>
        </span>
        <button
          v-if="tabs.state.tabs.length > 1"
          type="button"
          class="tab-close"
          data-testid="tab-close"
          :aria-label="`关闭标签页 ${tab.title}`"
          :title="`关闭标签页（不影响进行中的传输）`"
          @click.stop="onClose(tab.id)"
        >
          <X :size="13" :stroke-width="2" />
        </button>
      </div>
      <button
        type="button"
        class="tab-add"
        data-testid="tab-new"
        aria-label="新建标签页"
        title="新建标签页 (Ctrl+T)"
        @click="tabs.createTab()"
      >
        <Plus :size="15" :stroke-width="1.9" />
      </button>
    </div>
    <div class="tab-spacer" />
    <span class="tab-hint" aria-hidden="true">Ctrl+T 新建 · Ctrl+W 关闭 · Ctrl+Tab 切换 · 可拖动标签排序</span>
    <button
      type="button"
      class="tab-window-btn"
      data-testid="tab-new-window"
      title="在新窗口打开独立工作区（可把文件拖到另一窗口）"
      @click="openNewWindow"
    >
      <AppWindow :size="15" :stroke-width="1.75" />
      <span>新窗口</span>
    </button>
  </nav>
</template>

<style scoped>
.tab-bar {
  display: flex;
  align-items: flex-end;
  gap: var(--space-2);
  height: 38px;
  padding: 4px var(--space-3) 0;
  background: var(--surface-inset);
  border-bottom: 1px solid var(--border-subtle);
  flex-shrink: 0;
  user-select: none;
  min-width: 0;
}
.tab-strip {
  display: flex;
  align-items: flex-end;
  gap: 3px;
  min-width: 0;
  overflow-x: auto;
  scrollbar-width: none;
  height: 100%;
  padding-top: 3px;
}
.tab-strip::-webkit-scrollbar {
  display: none;
}
.tab-item {
  position: relative;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 31px;
  max-width: 220px;
  min-width: 100px;
  padding: 0 6px 0 12px;
  border-radius: var(--radius-lg) var(--radius-lg) 0 0;
  border: 1px solid transparent;
  border-bottom: none;
  color: var(--ink-secondary);
  font-size: var(--text-xs);
  cursor: default;
  flex-shrink: 0;
  outline: none;
  transition: background-color var(--dur-fast) var(--ease-out), color var(--dur-fast) var(--ease-out);
}
.tab-item:hover {
  background: rgba(255, 255, 255, 0.65);
  color: var(--ink);
}
[data-theme="dark"] .tab-item:hover {
  background: rgba(255, 255, 255, 0.06);
}
.tab-item:focus-visible {
  box-shadow: inset 0 0 0 2px var(--accent);
}
.tab-active {
  background: var(--surface);
  border-color: var(--border-subtle);
  color: var(--ink);
  font-weight: 500;
  z-index: 1;
}
.tab-active::after {
  content: '';
  position: absolute;
  bottom: -1px;
  left: 0;
  right: 0;
  height: 2px;
  background: var(--surface);
}
.tab-active::before {
  content: '';
  position: absolute;
  top: 0;
  left: 10px;
  right: 10px;
  height: 2px;
  border-radius: var(--radius-full);
  background: var(--accent);
}
.tab-drop-target {
  box-shadow: inset 2px 0 0 0 var(--accent);
  background: var(--accent-soft);
}
.tab-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--border-strong);
  flex-shrink: 0;
}
.tab-active .tab-dot {
  background: var(--accent);
}
.tab-title {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.tab-moves {
  display: none;
  align-items: center;
  gap: 0;
  flex-shrink: 0;
}
.tab-item:hover .tab-moves,
.tab-active .tab-moves {
  display: inline-flex;
}
.tab-move,
.tab-close,
.tab-add,
.tab-window-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  border: none;
  background: transparent;
  color: var(--muted);
  cursor: pointer;
  border-radius: var(--radius-sm);
  font: inherit;
}
.tab-move {
  width: 16px;
  height: 20px;
  font-size: 15px;
  line-height: 1;
  padding: 0;
}
.tab-move:disabled {
  opacity: 0.3;
  cursor: default;
}
.tab-close {
  width: 20px;
  height: 20px;
  padding: 0;
  flex-shrink: 0;
}
.tab-move:hover:not(:disabled),
.tab-close:hover {
  background: var(--surface-hover);
  color: var(--ink);
}
.tab-close:hover {
  color: var(--accent-ink);
}
.tab-add {
  width: 26px;
  height: 26px;
  flex-shrink: 0;
  margin-left: 2px;
}
.tab-add:hover {
  background: var(--surface-hover);
  color: var(--ink);
}
.tab-spacer {
  flex: 1;
  min-width: 8px;
}
.tab-hint {
  font-size: var(--text-xs);
  color: var(--muted);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  min-width: 0;
  opacity: 0.85;
}
.tab-window-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 26px;
  margin-bottom: 5px;
  padding: 0 10px;
  font-size: var(--text-xs);
  flex-shrink: 0;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--surface);
  color: var(--ink);
  white-space: nowrap;
}
.tab-add {
  margin-bottom: 2px;
}
.tab-hint {
  margin-bottom: 7px;
}
.tab-window-btn:hover {
  background: var(--surface-hover);
}
@media (max-width: 960px) {
  .tab-hint {
    display: none;
  }
}
</style>
