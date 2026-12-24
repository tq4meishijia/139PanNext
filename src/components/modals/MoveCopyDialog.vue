<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { ChevronRight, Folder, FolderOpen } from '@lucide/vue';
import BaseModal from './BaseModal.vue';
import type { FileItem } from '../../types/api';
import { cloudApi } from '../../api/cloud';
import { parseIpcError } from '../../utils/error';
import { isInvalidMoveTarget, joinRemotePath } from '../../utils/fileOps';

interface PickerNode {
  key: string;
  name: string;
  path: string;
  folderId?: string;
  depth: number;
}

const props = defineProps<{
  open: boolean;
  mode: 'move' | 'copy';
  sources: FileItem[];
  currentDomain: string;
  currentPath: string;
}>();

const emit = defineEmits<{ close: []; confirm: [targetPath: string] }>();

const manualPath = ref('');
const selectedPath = ref('/');
const selectedFolderId = ref<string | null>(null);
const cache = ref<Record<string, FileItem[]>>({});
const expanded = ref<string[]>(['root']);
const loadingKeys = ref<string[]>([]);
const treeError = ref('');
const busy = ref(false);

async function loadChildren(key: string, path?: string, folderId?: string, force = false) {
  if (loadingKeys.value.includes(key)) return;
  if (!force && cache.value[key]) return;
  loadingKeys.value.push(key);
  try {
    const res = await cloudApi.listDir({
      domain: props.currentDomain === 'personal_new' ? 'personal_new' : 'personal_new',
      path: path || null,
      folderId: folderId || null,
      cloudId: null,
    });
    cache.value = { ...cache.value, [key]: res.items.filter((i) => i.isDir) };
    treeError.value = '';
  } catch (e) {
    treeError.value = parseIpcError(e).message;
  } finally {
    loadingKeys.value = loadingKeys.value.filter((k) => k !== key);
  }
}

watch(
  () => props.open,
  (o) => {
    if (o) {
      manualPath.value = '';
      selectedPath.value = '/';
      selectedFolderId.value = null;
      expanded.value = ['root'];
      busy.value = false;
      void loadChildren('root', '/', undefined, true);
    }
  },
);

const flatNodes = computed<PickerNode[]>(() => {
  const out: PickerNode[] = [{ key: 'root', name: '根目录', path: '/', folderId: undefined, depth: 0 }];
  const walk = (parentKey: string, parentPath: string, depth: number) => {
    for (const it of cache.value[parentKey] || []) {
      const full = joinRemotePath(parentPath, it.name);
      const key = it.id || full;
      out.push({ key, name: it.name, path: full, folderId: it.id, depth });
      if (expanded.value.includes(key)) walk(key, full, depth + 1);
    }
  };
  if (expanded.value.includes('root')) walk('root', '/', 1);
  return out;
});

const targetPath = computed(() => manualPath.value.trim() || selectedPath.value);
const blockReason = computed(() => isInvalidMoveTarget(props.sources, props.currentPath, targetPath.value, props.mode === 'copy'));

function selectNode(n: PickerNode) {
  selectedPath.value = n.path;
  selectedFolderId.value = n.folderId || null;
}

function toggleNode(n: PickerNode) {
  if (expanded.value.includes(n.key)) {
    expanded.value = expanded.value.filter((k) => k !== n.key);
  } else {
    expanded.value = [...expanded.value, n.key];
    void loadChildren(n.key, n.path, n.folderId);
  }
}

function submit() {
  if (blockReason.value || busy.value) return;
  busy.value = true;
  emit('confirm', targetPath.value);
}
</script>

<template>
  <BaseModal
    :open="open"
    :title="`${mode === 'move' ? '移动' : '复制'} ${sources.length} 项到…`"
    :subtitle="sources.length > 1 ? `「${sources[0]?.name}」等 ${sources.length} 项` : sources[0]?.name"
    :width="520"
    :close-disabled="busy"
    @close="emit('close')"
  >
    <div class="mc-body">
      <div class="dir-tree-box">
        <div
          v-for="n in flatNodes"
          :key="n.key"
          class="dir-node"
          :class="{ 'dir-selected': selectedPath === n.path && !manualPath.trim() }"
          :style="{ paddingLeft: `${8 + n.depth * 16}px` }"
          @click="selectNode(n)"
          @dblclick="toggleNode(n)"
        >
          <button type="button" class="dir-exp" :aria-label="`展开 ${n.name}`" @click.stop="toggleNode(n)">
            <ChevronRight :size="16" :stroke-width="1.75" :class="{ 'chev-on': expanded.includes(n.key) }" class="chev" />
          </button>
          <FolderOpen v-if="expanded.includes(n.key)" :size="16" :stroke-width="1.75" class="dir-icon" />
          <Folder v-else :size="16" :stroke-width="1.75" class="dir-icon" />
          <span class="dir-name">{{ n.name }}</span>
        </div>
        <div v-if="treeError" class="error-text" style="padding: 8px">目录加载失败：{{ treeError }}</div>
      </div>

      <div class="target-line">当前选中目标位置：<span class="target-path">{{ targetPath }}</span></div>

      <div class="manual-block">
        <label for="move-copy-manual" class="mc-label">或手动输入目标路径</label>
        <input
          id="move-copy-manual"
          v-model="manualPath"
          class="input"
          data-testid="move-copy-input"
          placeholder="例如 /备份/2026"
        />
      </div>

      <p v-if="blockReason" class="error-text">{{ blockReason }}</p>
      <p v-if="currentDomain !== 'personal_new'" class="muted-text">跨存储域暂不支持直接移动，请在个人云新版内操作</p>
    </div>
    <template #footer>
      <button type="button" class="btn btn-secondary" data-testid="modal-cancel-btn" :disabled="busy" @click="emit('close')">取消</button>
      <button
        type="button"
        class="btn btn-primary"
        data-testid="move-copy-confirm"
        :disabled="!!blockReason || busy"
        :data-loading="busy ? 'true' : undefined"
        @click="submit"
      >
        {{ busy ? '正在提交…' : (mode === 'move' ? '移动到此处' : '复制到此处') }}
      </button>
    </template>
  </BaseModal>
</template>

<style scoped>
.mc-body {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}
.dir-tree-box {
  height: 240px;
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  overflow-y: auto;
  padding: var(--space-1);
}
.dir-node {
  height: 30px;
  display: flex;
  align-items: center;
  gap: var(--space-1);
  border-radius: var(--radius-sm);
  cursor: pointer;
}
.dir-node:hover {
  background: var(--surface-hover);
}
.dir-selected,
.dir-selected:hover {
  background: var(--accent-soft);
  color: var(--accent-ink);
}
.dir-exp {
  width: 20px;
  height: 24px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
}
.chev {
  color: var(--muted);
  transition: transform var(--dur-base) var(--ease-out);
}
.chev-on {
  transform: rotate(90deg);
}
.dir-icon {
  color: var(--icon-folder);
  flex-shrink: 0;
}
.dir-name {
  font-size: var(--text-sm);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.target-line {
  font-size: var(--text-xs);
  color: var(--muted);
}
.target-path {
  color: var(--accent-ink);
  font-weight: 500;
}
.manual-block {
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
}
.mc-label {
  font-size: var(--text-xs);
  color: var(--ink-secondary);
}
</style>
