<script setup lang="ts">
import { ref } from 'vue';
import { Eye, EyeOff, FileInput } from '@lucide/vue';

const props = defineProps<{
  busy: boolean;
  errorMsg: string;
}>();

const emit = defineEmits<{
  submit: [authorization: string];
  importLegacy: [];
}>();

const authText = ref('');
const visible = ref(false);

function submit() {
  if (!authText.value.trim() || props.busy) return;
  emit('submit', authText.value);
}
</script>

<template>
  <div class="pane">
    <label for="auth-token-input" class="field-label">Authorization（base64 编码的 pc:account:token）</label>
    <div class="auth-input-row">
      <input
        id="auth-token-input"
        v-model="authText"
        class="input"
        :type="visible ? 'text' : 'password'"
        data-testid="auth-input"
        placeholder="粘贴 authorization 字符串"
        autocomplete="off"
        spellcheck="false"
        @keyup.enter="submit"
      />
      <button
        type="button"
        class="icon-btn eye-btn"
        data-testid="auth-toggle-visibility-btn"
        aria-label="显示或隐藏 Authorization"
        :title="visible ? '隐藏 Authorization' : '显示 Authorization'"
        @click="visible = !visible"
      >
        <EyeOff v-if="visible" :size="16" :stroke-width="1.75" />
        <Eye v-else :size="16" :stroke-width="1.75" />
      </button>
    </div>

    <div>
      <button type="button" class="btn btn-secondary import-btn" data-testid="import-legacy-btn" :disabled="busy" @click="emit('importLegacy')">
        <FileInput :size="16" :stroke-width="1.75" />
        <span>{{ busy ? '正在处理…' : '从旧版配置一键导入' }}</span>
      </button>
      <p class="muted-text">只读导入 ~/.cmcc139.json 并用 Windows DPAPI 重新加密保存，不会修改原文件。</p>
    </div>

    <p v-if="errorMsg" class="error-text">{{ errorMsg }}</p>

    <div class="submit-row">
      <p class="dpapi-note">凭据将使用 Windows DPAPI 加密保存在 %APPDATA%\139PanNext，不会上传到其他服务器。</p>
      <button
        type="button"
        class="btn btn-primary"
        data-testid="login-submit-btn"
        :disabled="busy || !authText.trim()"
        :data-loading="busy ? 'true' : undefined"
        @click="submit"
      >
        {{ busy ? '正在验证…' : '验证并登录' }}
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
.auth-input-row {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}
.eye-btn {
  border: 1px solid var(--border);
  background: var(--surface);
}
.import-btn {
  align-self: flex-start;
}
.submit-row {
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: var(--space-3);
  margin-top: var(--space-2);
}
.dpapi-note {
  margin: 0;
  font-size: var(--text-xs);
  color: var(--muted);
  max-width: 30ch;
}
</style>
