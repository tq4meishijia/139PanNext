<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue';
import { Download, FolderArchive, FolderOpen, Link2, MoreHorizontal } from '@lucide/vue';
import type { FileItem } from '../../types/api';
import { fmtSize, fmtTime, splitFileName } from '../../utils/format';
import { validateFileName } from '../../utils/fileOps';
import FileThumbnail from './FileThumbnail.vue';

const props = defineProps<{
  item: FileItem;
  selected: boolean;
  renaming: boolean;
  siblings: FileItem[];
  tabbable: boolean;
}>();

const emit = defineEmits<{
  select: [e: MouseEvent];
  check: [checked: boolean, e: MouseEvent];
  open: [];
  contextmenu: [e: MouseEvent];
  more: [e: MouseEvent];
  renameCommit: [name: string];
  renameCancel: [];
  action: [kind: 'download' | 'link'];
}>();

const nameParts = computed(() => splitFileName(props.item.name));
const draft = ref('');
const renameInputRef = ref<HTMLInputElement | null>(null);
const renameErr = ref('');
const finished = ref(false);

watch(
  () => props.renaming,
  async (on) => {
    if (on) {
      finished.value = false;
      renameErr.value = '';
      draft.value = props.item.name;
      await nextTick();
      const el = renameInputRef.value;
      if (el) {
        el.focus();
        const dot = props.item.name.lastIndexOf('.');
        if (!props.item.isDir && dot > 0) el.setSelectionRange(0, dot);
        else el.select();
      }
    }
  },
  { immediate: true },
);

function commitRename() {
  if (finished.value) return;
  const val = draft.value.trim();
  if (val === props.item.name) {
    finished.value = true;
    emit('renameCancel');
    return;
  }
  const err = validateFileName(val, props.siblings.filter((s) => s.id !== props.item.id).map((s) => s.name));
  if (err) {
    renameErr.value = err;
    renameInputRef.value?.focus();
    return;
  }
  finished.value = true;
  emit('renameCommit', val);
}

function onBlur() {
  if (finished.value || !props.renaming) return;
  setTimeout(() => {
    if (finished.value) return;
    if (document.activeElement?.getAttribute('data-testid') === 'rename-confirm') return;
    if (renameErr.value) return;
    commitRename();
  }, 0);
}

function onCheck(e: MouseEvent) {
  const input = e.currentTarget as HTMLInputElement;
  emit('check', input.checked, e);
}
</script>

<template>
  <tr
    class="file-row"
    :class="{ 'row-selected': selected }"
    data-testid="file-row"
    :data-id="item.id"
    :data-name="item.name"
    :aria-selected="selected"
    :tabindex="tabbable ? 0 : -1"
    @click="emit('select', $event)"
    @dblclick="emit('open')"
    @contextmenu.prevent.stop="emit('contextmenu', $event)"
  >
    <td class="col-check" @click.stop>
      <input
        type="checkbox"
        class="row-checkbox"
        data-testid="file-select-checkbox"
        :checked="selected"
        :aria-label="`选择 ${item.name}`"
        @click="onCheck"
      />
    </td>
    <td class="col-name" :title="item.name">
      <div class="name-wrap">
        <!-- F22：懒加载 + 后端磁盘缓存缩略图；失败/加载中降级为现有文件类型图标 -->
        <FileThumbnail :item="item" :size="16" variant="row" />
        <template v-if="renaming">
          <input
            ref="renameInputRef"
            v-model="draft"
            class="rename-input"
            :class="{ 'rename-invalid': !!renameErr }"
            :title="renameErr || '输入新名称，Enter 确认，Esc 取消'"
            :aria-invalid="!!renameErr"
            data-testid="rename-input"
            @click.stop
            @dblclick.stop
            @keydown.enter.prevent.stop="commitRename"
            @keydown.esc.prevent.stop="finished = true; emit('renameCancel')"
            @blur="onBlur"
          />
          <button
            type="button"
            class="btn btn-sm btn-primary rename-ok"
            data-testid="rename-confirm"
            title="确认重命名"
            @mousedown.prevent
            @click.stop="commitRename"
          >
            确定
          </button>
        </template>
        <div v-else class="name-ellipsis">
          <span class="name-head">{{ nameParts.head }}</span>
          <span v-if="nameParts.tail" class="name-tail">{{ nameParts.tail }}</span>
        </div>
      </div>
    </td>
    <td class="col-size num" :title="item.isDir ? '文件夹' : String(item.size)">
      {{ item.isDir ? '—' : fmtSize(item.size) }}
    </td>
    <td class="col-time num" :title="item.updated || item.created">
      {{ fmtTime(item.updated || item.created) }}
    </td>
    <td class="col-actions" @click.stop @dblclick.stop>
      <div class="row-actions">
        <template v-if="item.isDir">
          <button
            type="button"
            class="icon-btn icon-btn-sm row-act"
            data-testid="archive-download-btn"
            :aria-label="`打包下载 ${item.name}`"
            :title="`打包下载（ZIP）：${item.name}`"
            @click.stop="emit('action', 'download')"
          >
            <FolderArchive :size="16" :stroke-width="1.75" />
          </button>
          <button
            type="button"
            class="icon-btn icon-btn-sm row-act"
            :aria-label="`打开 ${item.name}`"
            :title="`打开 ${item.name}`"
            @click="emit('open')"
          >
            <FolderOpen :size="16" :stroke-width="1.75" />
          </button>
        </template>
        <template v-else>
          <button
            type="button"
            class="icon-btn icon-btn-sm row-act"
            data-testid="download-btn"
            :aria-label="`下载 ${item.name}`"
            :title="`下载 ${item.name}`"
            @click.stop="emit('action', 'download')"
          >
            <Download :size="16" :stroke-width="1.75" />
          </button>
          <button
            type="button"
            class="icon-btn icon-btn-sm row-act"
            data-testid="direct-link-btn"
            :aria-label="`获取 ${item.name} 的下载直链`"
            :title="`下载直链：${item.name}`"
            @click.stop="emit('action', 'link')"
          >
            <Link2 :size="16" :stroke-width="1.75" />
          </button>
        </template>
        <button
          type="button"
          class="icon-btn icon-btn-sm row-act"
          data-testid="row-more-btn"
          :aria-label="`更多操作：${item.name}`"
          :title="`更多操作：${item.name}`"
          @click.stop="emit('more', $event)"
        >
          <MoreHorizontal :size="16" :stroke-width="1.75" />
        </button>
      </div>
    </td>
  </tr>
</template>

<style scoped>
.file-row {
  height: var(--row-h);
  border-bottom: 1px solid var(--border-subtle);
  color: var(--ink);
  outline: none;
}
.file-row:hover {
  background: var(--surface-hover);
}
.file-row:focus-visible {
  box-shadow: inset 0 0 0 2px var(--accent);
}
.row-selected,
.row-selected:hover {
  background: var(--accent-soft);
}
.col-check {
  width: 36px;
  text-align: center;
  vertical-align: middle;
}
.row-checkbox {
  accent-color: var(--accent);
  width: 14px;
  height: 14px;
  opacity: 0.75;
}
.file-row:hover .row-checkbox,
.row-selected .row-checkbox {
  opacity: 1;
}
.col-name {
  min-width: 200px;
  vertical-align: middle;
  padding: 0 var(--space-2);
}
.name-wrap {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-width: 0;
}
.name-ellipsis {
  display: flex;
  min-width: 0;
  flex: 1;
  overflow: hidden;
  white-space: nowrap;
}
.name-head {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  min-width: 0;
}
.name-tail {
  flex-shrink: 0;
}
.rename-input {
  flex: 1;
  min-width: 0;
  height: 28px;
  border: 2px solid var(--accent);
  border-radius: var(--radius-sm);
  padding: 0 var(--space-1);
  font-size: var(--text-sm);
  background: var(--surface);
  color: var(--ink);
}
.rename-invalid {
  border-color: var(--danger);
}
.rename-ok {
  flex-shrink: 0;
}
.col-size {
  width: 120px;
  text-align: right;
  padding-right: var(--space-4);
  color: var(--ink-secondary);
  font-size: var(--text-sm);
}
.col-time {
  width: 168px;
  padding: 0 var(--space-2);
  color: var(--ink-secondary);
  font-size: var(--text-sm);
}
.col-actions {
  width: 116px;
  padding-right: var(--space-3);
  text-align: right;
  vertical-align: middle;
}
.row-actions {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  opacity: 0;
  transition: opacity var(--dur-fast) var(--ease-out);
}
.file-row:hover .row-actions,
.file-row:focus-within .row-actions,
.row-actions:focus-within {
  opacity: 1;
}
.row-act {
  color: var(--ink-secondary);
}
</style>
