<script setup lang="ts">
import BaseModal from '../modals/BaseModal.vue';
import type { DownloadTask } from '../../types/api';

defineProps<{
  open: boolean;
  task: DownloadTask | null;
  busy?: boolean;
}>();

const emit = defineEmits<{ close: []; confirm: [] }>();
</script>

<template>
  <BaseModal :open="open" title="移除下载任务？" :subtitle="task?.name" :width="440" :close-disabled="busy" @close="emit('close')">
    <p class="remove-text">仅移除下载任务记录，不会删除已下载到本地的文件；未完成的临时文件（.aria2 控制文件及已下载部分）也会保留在磁盘上，稍后重试可继续下载。</p>
    <template #footer>
      <button type="button" class="btn btn-secondary" data-testid="modal-cancel-btn" data-autofocus :disabled="busy" @click="emit('close')">取消</button>
      <button
        type="button"
        class="btn btn-danger-outline"
        data-testid="download-remove-confirm-btn"
        :disabled="busy"
        :data-loading="busy ? 'true' : undefined"
        @click="emit('confirm')"
      >
        移除任务
      </button>
    </template>
  </BaseModal>
</template>

<style scoped>
.remove-text {
  margin: 0;
  font-size: var(--text-md);
  color: var(--ink);
  line-height: var(--leading-body);
}
</style>
