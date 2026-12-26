<script setup lang="ts">
import { computed } from 'vue';
import { LoaderCircle, Trash2, TriangleAlert } from '@lucide/vue';
import BaseModal from '../modals/BaseModal.vue';
import { useShareManageStore } from '../../stores/shareManage';

const share = useShareManageStore();
const revoke = computed(() => share.state.revoke);
const items = computed(() => share.state.revoke.targets);
const preview = computed(() => share.state.revoke.targets.slice(0, 5));
const moreCount = computed(() => Math.max(0, share.state.revoke.targets.length - 5));
const confirmText = computed(() => {
  const n = share.state.revoke.targets.length;
  return share.state.revoke.submitting ? '正在取消…' : n > 1 ? `确认取消（${n} 条）` : '确认取消分享';
});
</script>

<template>
  <BaseModal
    :open="revoke.open"
    :title="items.length > 1 ? `取消 ${items.length} 条分享？` : '取消这条分享？'"
    subtitle="取消后原分享链接将立即失效，且无法恢复"
    :width="460"
    :close-disabled="revoke.submitting"
    data-testid="revoke-share-dialog"
    @close="share.closeRevoke()"
  >
    <div class="revoke-warning" role="note">
      <span class="warn-icon" aria-hidden="true">
        <TriangleAlert :size="18" :stroke-width="1.75" />
      </span>
      <div class="warn-text">
        对方将无法再通过原链接访问这些内容；如仍需分享，请重新创建分享链接。
      </div>
    </div>

    <ul class="revoke-items" data-testid="revoke-share-targets">
      <li v-for="it in preview" :key="it.linkId" class="revoke-item">
        <Trash2 :size="14" :stroke-width="1.75" class="item-icon" />
        <span class="item-name" :title="it.name">{{ it.name }}</span>
      </li>
      <li v-if="moreCount > 0" class="revoke-more muted-text">… 以及另外 {{ moreCount }} 条分享</li>
    </ul>

    <p class="muted-text revoke-note">
      取消操作将逐条提交到服务端；如部分条目未能取消，会在完成后列出失败项及原因。
    </p>

    <p v-if="revoke.error" class="error-text revoke-error" role="alert" data-testid="revoke-share-error">
      {{ revoke.error }}
    </p>

    <template #footer>
      <button
        type="button"
        class="btn btn-secondary"
        data-testid="revoke-cancel"
        :disabled="revoke.submitting"
        @click="share.closeRevoke()"
      >
        暂不取消
      </button>
      <button
        type="button"
        class="btn btn-danger"
        data-testid="revoke-confirm"
        :disabled="revoke.submitting"
        :data-loading="revoke.submitting ? 'true' : undefined"
        data-autofocus
        @click="share.confirmRevoke()"
      >
        <LoaderCircle v-if="revoke.submitting" :size="15" :stroke-width="1.75" class="spin" />
        <span>{{ confirmText }}</span>
      </button>
    </template>
  </BaseModal>
</template>

<style scoped>
.revoke-warning {
  display: flex;
  align-items: flex-start;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-md);
  background: var(--warning-bg);
  color: var(--warning-ink);
  margin-bottom: var(--space-3);
}
.warn-icon {
  flex-shrink: 0;
  margin-top: 1px;
}
.warn-text {
  font-size: var(--text-sm);
  line-height: 1.55;
}
.revoke-items {
  list-style: none;
  margin: 0;
  padding: var(--space-1) var(--space-2);
  background: var(--surface-inset);
  border-radius: var(--radius-sm);
  max-height: 164px;
  overflow-y: auto;
}
.revoke-item {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-height: 28px;
  font-size: var(--text-sm);
  color: var(--ink);
}
.item-icon {
  flex-shrink: 0;
  color: var(--muted);
}
.item-name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.revoke-more {
  padding: var(--space-1) 0;
  font-size: var(--text-xs);
}
.revoke-note {
  margin: var(--space-3) 0 0;
  font-size: var(--text-xs);
  line-height: 1.6;
}
.revoke-error {
  margin: var(--space-2) 0 0;
  font-size: var(--text-sm);
  word-break: break-word;
}
</style>
