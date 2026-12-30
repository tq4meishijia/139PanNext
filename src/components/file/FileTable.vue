<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue';
import { ArrowDown, ArrowUp, ArrowUpDown } from '@lucide/vue';
import type { FileItem } from '../../types/api';
import { useFilesStore } from '../../stores/files';
import { useUiStore } from '../../stores/ui';
import { buildItemMenu, runItemAction } from '../../utils/fileMenu';
import { joinRemotePath } from '../../utils/fileOps';
import { DRAG_MAX_ITEMS, type DragPayloadItem } from '../../api/crossWindowDrag';
import { startPointerGesture } from '../../features/crossWindow/dragGesture';
import FileRow from './FileRow.vue';

const props = defineProps<{
  items: FileItem[];
  loading: boolean;
}>();

const files = useFilesStore();
const ui = useUiStore();
const selectAllRef = ref<HTMLInputElement | null>(null);
const focusedId = ref<string | null>(null);

const allChecked = computed(() => props.items.length > 0 && props.items.every((i) => files.state.selectedIds.includes(i.id)));
const someChecked = computed(() => files.state.selectedIds.length > 0 && !allChecked.value);

watch(
  [allChecked, someChecked],
  () => {
    if (selectAllRef.value) {
      selectAllRef.value.checked = allChecked.value;
      selectAllRef.value.indeterminate = someChecked.value;
    }
  },
  { immediate: true },
);

watch(
  () => props.items.map((i) => i.id).join('|'),
  () => {
    if (!props.items.find((i) => i.id === focusedId.value)) {
      focusedId.value = props.items[0]?.id || null;
    }
  },
  { immediate: true },
);

function sortIcon(key: 'name' | 'size' | 'time') {
  if (files.state.sortKey !== key) return ArrowUpDown;
  return files.state.sortDir === 'asc' ? ArrowUp : ArrowDown;
}

function ariaSort(key: 'name' | 'size' | 'time'): 'ascending' | 'descending' | 'none' {
  if (files.state.sortKey !== key) return 'none';
  return files.state.sortDir === 'asc' ? 'ascending' : 'descending';
}

function onRowSelect(item: FileItem, e: MouseEvent) {
  focusedId.value = item.id;
  files.selectClick(item.id, { ctrl: e.ctrlKey || e.metaKey, shift: e.shiftKey });
}

function onRowCheck(item: FileItem, checked: boolean, e: MouseEvent) {
  if (e.shiftKey) {
    files.selectClick(item.id, { shift: true });
    return;
  }
  focusedId.value = item.id;
  files.toggleCheckbox(item.id, checked);
}

function onRowContext(item: FileItem, e: MouseEvent) {
  const tr = (e.currentTarget as HTMLElement) || null;
  ui.openContextMenu(e.clientX, e.clientY, buildItemMenu(item), tr);
}

function onRowMore(item: FileItem, e: MouseEvent) {
  const btn = e.currentTarget as HTMLElement;
  const rect = btn.getBoundingClientRect();
  const tr = btn.closest('tr');
  ui.openContextMenu(rect.left, rect.bottom + 2, buildItemMenu(item), tr as HTMLElement | null);
}

/**
 * F20 跨窗口拖拽源：按住行首手柄拖动。仅当前账号「个人云新版」可写文件页允许登记；
 * 若该行已勾选则把勾选项作为一组（最多 50 项，与 Rust 侧校验一致），否则只拖当前行。
 * 只传非敏感元数据（id/名称/是否目录/大小/远端路径），不传下载 URL 或任何凭据。
 */
function onRowDragStart(item: FileItem, ev: PointerEvent) {
  if (!files.canWrite.value || files.state.domain !== 'personal_new' || files.isShareView.value || ui.state.activeSection !== 'files') {
    ui.pushToast({ type: 'info', message: '仅当前账号的「个人云新版」文件页支持跨窗口拖拽（其他存储域仅支持浏览与下载）' });
    return;
  }
  const chosen = files.state.selectedIds.includes(item.id) ? files.selectedItems.value : [item];
  if (!chosen.length) return;
  const basePath = files.currentPath.value;
  const payload: DragPayloadItem[] = chosen.slice(0, DRAG_MAX_ITEMS).map((it) => ({
    id: it.id,
    name: it.name,
    isDir: Boolean(it.isDir),
    size: Number(it.size) || 0,
    path: joinRemotePath(basePath, it.name),
  }));
  if (chosen.length > DRAG_MAX_ITEMS) {
    ui.pushToast({ type: 'info', message: `单次最多拖拽 ${DRAG_MAX_ITEMS} 项，已取前 ${DRAG_MAX_ITEMS} 项` });
  }
  startPointerGesture(payload, ev);
}

function focusRowByIndex(idx: number) {
  const target = props.items[idx];
  if (!target) return;
  focusedId.value = target.id;
  void nextTick(() => {
    const el = document.querySelector<HTMLElement>(`[data-testid="file-row"][data-id="${CSS.escape(target.id)}"]`);
    el?.focus();
    el?.scrollIntoView({ block: 'nearest' });
  });
}

function onKeydown(e: KeyboardEvent) {
  const tag = (e.target as HTMLElement)?.tagName;
  if (tag === 'INPUT' || tag === 'TEXTAREA') return;
  if (files.state.renamingId) return;

  if (e.ctrlKey && (e.key === 'a' || e.key === 'A')) {
    e.preventDefault();
    files.setSelectAll(true);
    return;
  }
  const curIdx = props.items.findIndex((i) => i.id === focusedId.value);
  if (e.key === 'ArrowDown') {
    e.preventDefault();
    const next = Math.min(props.items.length - 1, curIdx + 1);
    if (e.shiftKey && props.items[next]) files.selectClick(props.items[next].id, { shift: true });
    focusRowByIndex(next);
  } else if (e.key === 'ArrowUp') {
    e.preventDefault();
    const next = Math.max(0, curIdx - 1);
    if (e.shiftKey && props.items[next]) files.selectClick(props.items[next].id, { shift: true });
    focusRowByIndex(next);
  } else if (e.key === 'Enter' && curIdx >= 0) {
    e.preventDefault();
    void files.openItem(props.items[curIdx]);
  } else if (e.key === ' ') {
    if (curIdx < 0) return;
    e.preventDefault();
    const item = props.items[curIdx];
    files.toggleCheckbox(item.id, !files.state.selectedIds.includes(item.id));
  } else if (e.key === 'F2') {
    e.preventDefault();
    if (!files.canWrite.value) {
      ui.pushToast({ type: 'info', message: '当前存储域仅支持浏览与下载' });
      return;
    }
    if (files.state.selectedIds.length !== 1) {
      ui.pushToast({ type: 'info', message: '请只选择一个项目进行重命名' });
      return;
    }
    files.state.renamingId = files.state.selectedIds[0];
  } else if (e.key === 'Delete') {
    if (!files.canWrite.value) return;
    if (files.state.selectedIds.length) {
      e.preventDefault();
      files.state.deleteItems = [];
      files.state.deleteOpen = true;
    }
  } else if (e.key === 'ContextMenu' || (e.shiftKey && e.key === 'F10')) {
    if (curIdx >= 0) {
      e.preventDefault();
      const item = props.items[curIdx];
      ui.openContextMenu(window.innerWidth / 2, 200, buildItemMenu(item), document.activeElement as HTMLElement | null);
    }
  }
}
</script>

<template>
  <div class="table-scroll" data-tab-scroll="files">
    <table
      class="file-table"
      data-testid="file-table"
      role="grid"
      aria-label="文件列表"
      :aria-rowcount="items.length"
      @keydown="onKeydown"
    >
      <colgroup>
        <col class="cg-check" />
        <col class="cg-name" />
        <col class="cg-size" />
        <col class="cg-time" />
        <col class="cg-actions" />
      </colgroup>
      <thead>
        <tr>
          <th class="th-check" scope="col">
            <input
              ref="selectAllRef"
              type="checkbox"
              class="head-checkbox"
              data-testid="select-all-checkbox"
              aria-label="全选当前目录"
              @change="files.setSelectAll(($event.target as HTMLInputElement).checked)"
            />
          </th>
          <th scope="col" class="th-name" :aria-sort="ariaSort('name')">
            <button type="button" class="sort-btn" data-testid="sort-name" @click="files.setSort('name')">
              <span>名称</span>
              <component :is="sortIcon('name')" :size="12" :stroke-width="1.75" :class="{ 'sort-active': files.state.sortKey === 'name' }" />
            </button>
          </th>
          <th scope="col" class="th-size" :aria-sort="ariaSort('size')">
            <button type="button" class="sort-btn sort-btn-right" data-testid="sort-size" @click="files.setSort('size')">
              <span>大小</span>
              <component :is="sortIcon('size')" :size="12" :stroke-width="1.75" :class="{ 'sort-active': files.state.sortKey === 'size' }" />
            </button>
          </th>
          <th scope="col" class="th-time col-time-head" :aria-sort="ariaSort('time')">
            <button type="button" class="sort-btn" data-testid="sort-time" @click="files.setSort('time')">
              <span>修改时间</span>
              <component :is="sortIcon('time')" :size="12" :stroke-width="1.75" :class="{ 'sort-active': files.state.sortKey === 'time' }" />
            </button>
          </th>
          <th scope="col" class="th-actions">操作</th>
        </tr>
      </thead>
      <tbody>
        <template v-if="loading && !items.length">
          <tr v-for="n in 8" :key="`sk-${n}`" class="skeleton-row" data-testid="file-skeleton-row">
            <td />
            <td><div class="sk-line sk-name" /></td>
            <td><div class="sk-line sk-size" /></td>
            <td class="col-time-cell"><div class="sk-line sk-time" /></td>
            <td />
          </tr>
        </template>
        <FileRow
          v-else
          v-for="item in items"
          :key="item.id"
          :item="item"
          :selected="files.state.selectedIds.includes(item.id)"
          :renaming="files.state.renamingId === item.id"
          :siblings="items"
          :tabbable="focusedId === item.id || (!focusedId && item.id === items[0]?.id)"
          @select="onRowSelect(item, $event)"
          @check="(checked, e) => onRowCheck(item, checked, e)"
          @open="files.openItem(item)"
          @contextmenu="onRowContext(item, $event)"
          @more="onRowMore(item, $event)"
          @rename-commit="files.rename(item, $event)"
          @rename-cancel="files.state.renamingId = null"
          @action="(kind) => runItemAction(kind === 'download' ? 'download' : 'direct-link', item)"
          @drag-start="onRowDragStart(item, $event)"
        />
      </tbody>
    </table>
  </div>
</template>

<style scoped>
.table-scroll {
  flex: 1;
  min-height: 0;
  overflow: auto;
  position: relative;
}
.file-table {
  width: 100%;
  border-collapse: collapse;
  table-layout: fixed;
}
.cg-check { width: 36px; }
.cg-size { width: 120px; }
.cg-time { width: 168px; }
.cg-actions { width: 116px; }
thead tr {
  position: sticky;
  top: 0;
  z-index: var(--z-sticky);
  background: var(--surface-inset);
  height: 38px;
}
th {
  font-size: var(--text-xs);
  font-weight: 600;
  color: var(--ink-secondary);
  text-align: left;
  border-bottom: 1px solid var(--border);
  padding: 0 var(--space-2);
}
.th-check {
  text-align: center;
  padding: 0;
}
.th-size {
  text-align: right;
  padding-right: var(--space-4);
}
.th-actions {
  text-align: right;
  padding-right: var(--space-3);
}
.head-checkbox {
  accent-color: var(--accent);
  width: 14px;
  height: 14px;
}
.sort-btn {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
  font-size: var(--text-xs);
  font-weight: 500;
  color: var(--muted);
  height: 28px;
}
.sort-btn:hover {
  color: var(--ink);
}
.sort-btn-right {
  flex-direction: row-reverse;
}
.sort-active {
  color: var(--accent-ink);
}
.skeleton-row {
  height: var(--row-h);
  border-bottom: 1px solid var(--border-subtle);
}
.sk-line {
  height: 12px;
  background: var(--surface-inset);
  border-radius: var(--radius-sm);
}
.sk-name { width: 40%; }
.sk-size { width: 80px; margin-left: auto; }
.sk-time { width: 110px; }
@media (max-width: 1279px) {
  .cg-time { width: 140px; }
}
@media (max-width: 1079px) {
  .col-time-head {
    display: none;
  }
  .cg-time { display: none; }
  .cg-size { width: 104px; }
  .cg-actions { width: 104px; }
  :deep(.col-time) { display: none; }
}
</style>
