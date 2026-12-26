<script setup lang="ts">
import { computed } from 'vue';
import { File, Folder, ShieldAlert } from '@lucide/vue';
import BaseModal from './BaseModal.vue';
import type { RecycleItem } from '../../types/api';

/**
 * 回收站危险操作二次确认：
 * - mode="delete"：永久删除所选项目（不可恢复）
 * - mode="clear"：清空回收站（不可恢复）
 * 默认焦点在“取消”上，避免回车误触；操作进行中禁止关闭/重复提交。
 */
const props = withDefaults(
  defineProps<{
    open: boolean;
    mode: 'delete' | 'clear';
    items?: RecycleItem[];
    busy?: boolean;
  }>(),
  { items: () => [], busy: false },
);

const emit = defineEmits<{ close: []; confirm: [] }>();

const count = computed(() => props.items.length);
const preview = computed(() => props.items.slice(0, 5));
const isClear = computed(() => props.mode === 'clear');
const title = computed(() => (isClear.value ? '清空回收站？' : '永久删除这些项目？'));
const confirmLabel = computed(() => {
  if (props.busy) return isClear.value ? '正在清空…' : '正在删除…';
  return isClear.value ? '确认清空（不可恢复）' : `永久删除（${count.value} 项，不可恢复）`;
});
</script>

<template>
  <BaseModal
    :open="open"
    :title="title"
    :width="460"
    :close-disabled="busy"
    data-testid="recycle-confirm-dialog"
    :data-mode="mode"
    @close="emit('close')"
  >
    <div class="rc-body">
      <div class="rc-warn" role="alert">
        <ShieldAlert :size="18" :stroke-width="1.9" class="rc-warn-icon" />
        <p class="rc-warn-text">
          <strong>{{ isClear ? '清空后不可恢复。' : '永久删除后不可恢复。' }}</strong>
          这些项目不会被放入回收站，也无法再还原；仅影响云盘中的内容，不会删除本机文件。
        </p>
      </div>

      <template v-if="isClear">
        <p class="rc-lead">
          将清空回收站内的<strong>全部项目</strong>（当前已加载 <strong class="num">{{ count }}</strong> 项{{ count > 0 ? '，其中含未加载的后续页也会一并清除' : '' }}）。
        </p>
      </template>
      <template v-else>
        <p class="rc-lead">将永久删除以下 <strong class="num">{{ count }}</strong> 项：</p>
        <div class="rc-list">
          <div v-for="it in preview" :key="it.id" class="rc-item" :title="it.name">
            <Folder v-if="it.isDir" :size="16" :stroke-width="1.75" class="rc-icon" />
            <File v-else :size="16" :stroke-width="1.75" class="rc-icon" />
            <span class="rc-name">{{ it.name || it.id }}</span>
          </div>
          <div v-if="count > preview.length" class="rc-more">…以及其他 {{ count - preview.length }} 项</div>
        </div>
      </template>
      <p class="rc-note">请确认后继续；点击“取消”或按 Esc 可返回。</p>
    </div>

    <template #footer>
      <button
        type="button"
        class="btn btn-secondary"
        data-testid="recycle-confirm-cancel"
        data-autofocus
        :disabled="busy"
        @click="emit('close')"
      >
        取消
      </button>
      <button
        type="button"
        class="btn btn-danger"
        :data-testid="isClear ? 'recycle-clear-confirm' : 'recycle-delete-confirm'"
        :disabled="busy"
        :data-loading="busy ? 'true' : undefined"
        @click="emit('confirm')"
      >
        {{ confirmLabel }}
      </button>
    </template>
  </BaseModal>
</template>

<style scoped>
.rc-body {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}
.rc-warn {
  display: flex;
  align-items: flex-start;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-sm);
  background: var(--danger-bg);
  color: var(--danger-ink);
}
.rc-warn-icon {
  flex-shrink: 0;
  margin-top: 1px;
}
.rc-warn-text {
  margin: 0;
  font-size: var(--text-xs);
  line-height: 1.6;
}
.rc-warn-text strong {
  font-weight: 600;
}
.rc-lead {
  margin: 0;
  font-size: var(--text-md);
  color: var(--ink);
}
.rc-lead strong {
  font-weight: 500;
}
.rc-list {
  background: var(--bg);
  border-radius: var(--radius-sm);
  padding: var(--space-2) var(--space-3);
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
}
.rc-item {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  font-size: var(--text-xs);
  color: var(--ink);
  min-width: 0;
}
.rc-icon {
  color: var(--muted);
  flex-shrink: 0;
}
.rc-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.rc-more {
  font-size: var(--text-xs);
  color: var(--muted);
}
.rc-note {
  margin: 0;
  font-size: var(--text-xs);
  color: var(--ink-secondary);
}
</style>
