<script setup lang="ts">
import { computed } from 'vue';
import { File, Trash2 } from '@lucide/vue';
import BaseModal from './BaseModal.vue';
import type { FileItem } from '../../types/api';

const props = defineProps<{
  open: boolean;
  items: FileItem[];
  busy?: boolean;
}>();

const emit = defineEmits<{ close: []; confirm: [] }>();

const preview = computed(() => props.items.slice(0, 5));
</script>

<template>
  <BaseModal :open="open" title="移入回收站？" :width="440" :close-disabled="busy" data-testid="delete-dialog" @close="emit('close')">
    <div class="del-body">
      <p class="del-lead">将把以下 <strong class="num">{{ items.length }}</strong> 项内容移入回收站，可在云盘回收站恢复：</p>
      <div class="del-list">
        <div v-for="it in preview" :key="it.id" class="del-item" :title="it.name">
          <Trash2 v-if="it.isDir" style="display:none" />
          <File :size="16" :stroke-width="1.75" class="del-icon" />
          <span class="del-name">{{ it.name }}</span>
        </div>
        <div v-if="items.length > 5" class="del-more">…以及其他 {{ items.length - 5 }} 项</div>
      </div>
      <p class="del-note">固定说明：移入回收站，可在云盘回收站恢复。移入后仍占用云盘空间，可在云盘回收站中还原或清空。</p>
    </div>
    <template #footer>
      <button type="button" class="btn btn-secondary" data-testid="modal-cancel-btn" data-autofocus :disabled="busy" @click="emit('close')">取消</button>
      <button
        type="button"
        class="btn btn-danger"
        data-testid="delete-confirm"
        :disabled="busy"
        :data-loading="busy ? 'true' : undefined"
        @click="emit('confirm')"
      >
        {{ busy ? '正在处理…' : `移入回收站（${items.length} 项）` }}
      </button>
    </template>
  </BaseModal>
</template>

<style scoped>
.del-body {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}
.del-lead {
  margin: 0;
  font-size: var(--text-md);
  color: var(--ink);
}
.del-lead strong {
  font-weight: 500;
}
.del-list {
  background: var(--bg);
  border-radius: var(--radius-sm);
  padding: var(--space-2) var(--space-3);
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
}
.del-item {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  font-size: var(--text-xs);
  color: var(--ink);
  min-width: 0;
}
.del-icon {
  color: var(--muted);
  flex-shrink: 0;
}
.del-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.del-more {
  font-size: var(--text-xs);
  color: var(--muted);
}
.del-note {
  margin: 0;
  font-size: var(--text-xs);
  color: var(--ink-secondary);
}
</style>
