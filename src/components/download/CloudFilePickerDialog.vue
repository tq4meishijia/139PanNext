<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { ChevronRight, Folder, LoaderCircle } from '@lucide/vue';
import BaseModal from '../modals/BaseModal.vue';
import type { FileItem } from '../../types/api';
import { cloudApi } from '../../api/cloud';
import { parseIpcError } from '../../utils/error';
import { fmtSize } from '../../utils/format';
import { joinRemotePath } from '../../utils/fileOps';
import FileTypeIcon from '../file/FileTypeIcon.vue';

const props = defineProps<{ open: boolean }>();

const emit = defineEmits<{
  close: [];
  confirm: [items: FileItem[]];
}>();

const crumbs = ref<{ name: string; path: string; folderId?: string }[]>([{ name: '根目录', path: '/' }]);
const items = ref<FileItem[]>([]);
const loading = ref(false);
const error = ref('');
const chosen = ref<Record<string, FileItem>>({});

const currentPath = computed(() => crumbs.value[crumbs.value.length - 1].path);
const selectedList = computed(() => Object.values(chosen.value));

async function load() {
  loading.value = true;
  error.value = '';
  try {
    const last = crumbs.value[crumbs.value.length - 1];
    const res = await cloudApi.listDir({ domain: 'personal_new', path: last.path, folderId: last.folderId || null });
    items.value = res.items;
  } catch (e) {
    error.value = parseIpcError(e).message;
    items.value = [];
  } finally {
    loading.value = false;
  }
}

watch(
  () => props.open,
  (o) => {
    if (o) {
      chosen.value = {};
      crumbs.value = [{ name: '根目录', path: '/' }];
      void load();
    }
  },
);

async function goCrumb(idx: number) {
  crumbs.value = crumbs.value.slice(0, idx + 1);
  await load();
}

async function enterDir(item: FileItem) {
  if (!item.isDir) return;
  crumbs.value = [...crumbs.value, { name: item.name, path: joinRemotePath(currentPath.value, item.name), folderId: item.id }];
  await load();
}

function toggleFile(item: FileItem, checked: boolean) {
  const next = { ...chosen.value };
  if (checked) next[item.id] = item;
  else delete next[item.id];
  chosen.value = next;
}
</script>

<template>
  <BaseModal :open="open" title="选择云盘文件下载" :width="620" @close="emit('close')">
    <div class="picker-body">
      <nav class="picker-crumbs" aria-label="云盘目录导航">
        <template v-for="(c, idx) in crumbs" :key="`${idx}-${c.name}`">
          <ChevronRight v-if="idx > 0" :size="12" :stroke-width="1.75" class="sep" />
          <button type="button" class="crumb-link" @click="goCrumb(idx)">{{ c.name }}</button>
        </template>
      </nav>

      <div class="picker-list">
        <div v-if="loading" class="picker-center muted-text">
          <LoaderCircle :size="16" class="spin" /> 正在加载云盘目录…
        </div>
        <div v-else-if="error" class="error-text" style="padding: 16px">{{ error }}</div>
        <div v-else-if="!items.length" class="picker-center muted-text">此目录为空</div>
        <template v-else>
          <div
            v-for="it in items"
            :key="it.id"
            class="picker-row"
            @dblclick="enterDir(it)"
          >
            <input
              v-if="!it.isDir"
              type="checkbox"
              class="picker-cb"
              :checked="!!chosen[it.id]"
              :aria-label="`选择 ${it.name}`"
              @change="toggleFile(it, ($event.target as HTMLInputElement).checked)"
            />
            <span v-else class="cb-placeholder" />
            <Folder v-if="it.isDir" :size="16" :stroke-width="1.75" class="folder-ic" />
            <FileTypeIcon v-else :name="it.name" :is-dir="false" :size="16" />
            <span class="picker-name" :title="it.name">{{ it.name }}</span>
            <span class="picker-size">{{ it.isDir ? '' : fmtSize(it.size) }}</span>
            <button v-if="it.isDir" type="button" class="btn btn-sm btn-ghost" @click="enterDir(it)">进入</button>
          </div>
        </template>
      </div>
      <div class="muted-text">已勾选 {{ selectedList.length }} 个文件</div>
    </div>

    <template #footer>
      <button type="button" class="btn btn-secondary" data-testid="modal-cancel-btn" @click="emit('close')">取消</button>
      <button
        type="button"
        class="btn btn-primary"
        :disabled="!selectedList.length"
        @click="emit('confirm', selectedList)"
      >
        加入下载（{{ selectedList.length }} 个文件）
      </button>
    </template>
  </BaseModal>
</template>

<style scoped>
.picker-body {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}
.picker-crumbs {
  display: flex;
  align-items: center;
  gap: 2px;
  flex-wrap: wrap;
}
.crumb-link {
  color: var(--accent-ink);
  font-size: var(--text-sm);
  padding: 2px var(--space-1);
  border-radius: var(--radius-sm);
}
.crumb-link:hover {
  background: var(--accent-soft);
}
.sep {
  color: var(--muted);
}
.picker-list {
  height: 300px;
  overflow-y: auto;
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  padding: var(--space-1);
}
.picker-center {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-2);
  padding: var(--space-8);
}
.picker-row {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  height: 34px;
  padding: 0 var(--space-2);
  border-radius: var(--radius-sm);
}
.picker-row:hover {
  background: var(--surface-hover);
}
.picker-cb {
  accent-color: var(--accent);
  width: 14px;
  height: 14px;
}
.cb-placeholder {
  width: 14px;
}
.folder-ic {
  color: var(--icon-folder);
}
.picker-name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: var(--text-sm);
}
.picker-size {
  font-size: var(--text-xs);
  color: var(--muted);
  font-variant-numeric: tabular-nums;
}
</style>
