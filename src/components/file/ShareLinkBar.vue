<script setup lang="ts">
import { nextTick, ref } from 'vue';
import { Link2 } from '@lucide/vue';
import { useFilesStore } from '../../stores/files';

const files = useFilesStore();
const passwordRef = ref<HTMLInputElement | null>(null);

async function submit() {
  await files.openShare();
  if (files.state.share.needPassword && files.state.share.error) {
    await nextTick();
    passwordRef.value?.focus();
    passwordRef.value?.select();
  }
}
</script>

<template>
  <div class="share-bar-wrap">
    <div class="share-bar">
      <Link2 :size="16" :stroke-width="1.75" class="share-icon" />
      <input
        v-model="files.state.share.input"
        class="input share-input"
        data-testid="share-link-input"
        placeholder="粘贴分享链接，或输入 link_id / link_id#提取码"
        aria-label="分享链接"
        @keydown.enter="submit"
      />
      <input
        ref="passwordRef"
        v-model="files.state.share.passwordInput"
        class="input pwd-input"
        :class="{ 'pwd-error': files.state.share.needPassword && !!files.state.share.error }"
        data-testid="share-link-password-input"
        placeholder="提取码（选填）"
        aria-label="提取码"
        @keydown.enter="submit"
      />
      <button
        type="button"
        class="btn btn-primary"
        data-testid="share-link-open"
        :data-loading="files.state.share.loading ? 'true' : undefined"
        :disabled="files.state.share.loading"
        @click="submit"
      >
        {{ files.state.share.loading ? '正在打开…' : '打开分享' }}
      </button>
    </div>
    <div v-if="files.state.share.hint" class="error-text share-hint">{{ files.state.share.hint }}</div>
    <div v-else-if="files.state.share.needPassword && files.state.share.error" class="error-text share-hint">
      提取码不正确或缺失，请在右侧提取码框核对后重试
    </div>
  </div>
</template>

<style scoped>
.share-bar-wrap {
  position: relative;
  display: flex;
  flex-direction: column;
  padding: 0 var(--space-4) var(--space-2);
}
.share-bar {
  height: 44px;
  display: flex;
  align-items: center;
  gap: var(--space-2);
  padding: 0 var(--space-3);
  background: var(--surface);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-md);
}
.share-icon {
  color: var(--accent-ink);
  flex-shrink: 0;
}
.share-input {
  flex: 1;
  min-width: 0;
  border: none;
  background: transparent;
  font-size: var(--text-sm);
}
.share-input:focus {
  border: none;
}
.pwd-input {
  width: 120px;
  flex-shrink: 0;
}
.pwd-error {
  border-color: var(--danger);
}
.share-hint {
  position: absolute;
  top: 46px;
  right: var(--space-4);
  background: var(--surface);
  border: 1px solid var(--border-subtle);
  box-shadow: var(--shadow-sm);
  border-radius: var(--radius-sm);
  padding: var(--space-1) var(--space-2);
  z-index: var(--z-sticky);
}
</style>
