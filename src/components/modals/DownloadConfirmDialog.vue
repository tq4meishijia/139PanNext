<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import BaseModal from './BaseModal.vue';
import type { FileItem } from '../../types/api';
import { fmtSize } from '../../utils/format';
import { pickDirectory } from '../../api/client';

const props = defineProps<{
  open: boolean;
  files: FileItem[];
  defaultDir: string;
}>();

const emit = defineEmits<{ close: []; confirm: [dir: string] }>();

const dir = ref('');

watch(
  () => props.open,
  (o) => {
    if (o) dir.value = props.defaultDir || '';
  },
  { immediate: true },
);

const totalSize = computed(() => props.files.reduce((s, f) => s + (f.isDir ? 0 : f.size || 0), 0));
const dirCount = computed(() => props.files.filter((f) => f.isDir).length);
const fileCount = computed(() => props.files.filter((f) => !f.isDir).length);
const hasDirs = computed(() => dirCount.value > 0);

async function browse() {
  try {
    const picked = await pickDirectory(dir.value);
    if (picked) dir.value = picked;
  } catch {
    // keep manual input usable
  }
}
</script>

<template>
  <BaseModal :open="open" :title="hasDirs ? '打包下载确认' : '批量下载确认'" :width="440" @close="emit('close')">
    <div class="dl-body">
      <p v-if="hasDirs" class="dl-summary" data-testid="download-confirm-summary">
        即将打包下载 {{ files.length }} 个项目（{{ dirCount }} 个文件夹{{ fileCount ? `、${fileCount} 个文件` : '' }}），由 139 服务端压缩为 1 个 ZIP
      </p>
      <p v-else class="dl-summary">即将下载 {{ files.length }} 个项目，总大小约 {{ fmtSize(totalSize) }}</p>
      <label for="batch-dl-dir" class="dl-label">保存目录</label>
      <div class="dl-row">
        <input id="batch-dl-dir" v-model="dir" class="input" placeholder="选择保存目录" />
        <button type="button" class="btn btn-secondary" @click="browse">浏览…</button>
      </div>
      <p v-if="hasDirs" class="muted-text" data-testid="download-confirm-hint">
        文件夹及其中的全部内容会由服务端打包为 ZIP，压缩后大小以实际为准；生成期间请保持应用运行，可在文件页顶部取消。ZIP 生成后自动交给内建 aria2 引擎下载，同名 ZIP 将自动追加 (1) 避免覆盖，不会覆盖或删除本地已有文件。
      </p>
      <p v-else class="muted-text">同名文件将自动追加 (1) 避免覆盖。下载将交给内建 aria2 引擎执行。</p>
    </div>
    <template #footer>
      <button type="button" class="btn btn-secondary" data-testid="modal-cancel-btn" @click="emit('close')">取消</button>
      <button
        type="button"
        class="btn btn-primary"
        data-testid="download-confirm"
        :disabled="!dir.trim() || !files.length"
        @click="emit('confirm', dir.trim())"
      >
        {{ hasDirs ? '开始打包并下载' : '开始下载到此处' }}
      </button>
    </template>
  </BaseModal>
</template>

<style scoped>
.dl-body {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}
.dl-summary {
  margin: 0 0 var(--space-1);
  color: var(--ink);
  font-size: var(--text-md);
}
.dl-label {
  font-size: var(--text-sm);
  color: var(--ink-secondary);
}
.dl-row {
  display: flex;
  gap: var(--space-2);
}
</style>
