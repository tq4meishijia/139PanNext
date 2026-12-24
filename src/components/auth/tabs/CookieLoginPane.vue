<script setup lang="ts">
import { ref } from 'vue';

const props = defineProps<{
  busy: boolean;
  errorMsg: string;
}>();

const emit = defineEmits<{ submit: [mailCookies: string] }>();

const cookieText = ref('');

function submit() {
  if (!cookieText.value.trim() || props.busy) return;
  emit('submit', cookieText.value);
}
</script>

<template>
  <div class="pane">
    <label for="cookie-textarea" class="field-label">139 邮箱 Cookie（需包含 Os_SSo_Sid 与 RMKEY 字段）</label>
    <textarea
      id="cookie-textarea"
      v-model="cookieText"
      rows="4"
      class="input mono-area"
      placeholder="从 mail.10086.cn 已登录会话中复制完整 Cookie 字符串粘贴到这里"
      data-autofocus
    />
    <p class="muted-text">仅用于换取云盘登录态；Cookie 过期后需重新粘贴，推荐使用内嵌窗口登录。</p>
    <p v-if="errorMsg" class="error-text">{{ errorMsg }}</p>
    <div class="submit-row">
      <span />
      <button
        type="button"
        class="btn btn-primary"
        data-testid="login-submit-btn"
        :disabled="busy || !cookieText.trim()"
        :data-loading="busy ? 'true' : undefined"
        @click="submit"
      >
        {{ busy ? '正在验证…' : '登录' }}
      </button>
    </div>
  </div>
</template>

<style scoped>
.pane {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}
.field-label {
  font-size: var(--text-sm);
  color: var(--ink-secondary);
}
.mono-area {
  font-family: var(--font-mono);
  font-size: var(--text-xs);
}
.submit-row {
  display: flex;
  justify-content: space-between;
  align-items: center;
}
</style>
