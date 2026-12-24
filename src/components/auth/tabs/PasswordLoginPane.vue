<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue';
import { Eye, EyeOff, MessageSquare } from '@lucide/vue';

const props = defineProps<{
  busy: boolean;
  smsRequired: boolean;
  smsMessage: string;
  errorMsg: string;
}>();

const emit = defineEmits<{
  submit: [payload: { username: string; password: string; smsCode?: string }];
}>();

const username = ref('');
const password = ref('');
const smsCode = ref('');
const showPwd = ref(false);
const smsInputRef = ref<HTMLInputElement | null>(null);

watch(
  () => props.smsRequired,
  async (req) => {
    if (req) {
      await nextTick();
      smsInputRef.value?.focus();
    }
  },
);

const phoneTail = computed(() => {
  const u = username.value.trim();
  return /^1\d{10}$/.test(u) ? u.slice(-4) : '';
});

function submit() {
  if (props.busy || !username.value.trim() || !password.value) return;
  if (props.smsRequired && !smsCode.value.trim()) return;
  emit('submit', {
    username: username.value.trim(),
    password: password.value,
    smsCode: props.smsRequired ? smsCode.value.trim() : undefined,
  });
}
</script>

<template>
  <div class="pane">
    <div class="info-bar">密码和短信验证码只在本次登录内存中使用，绝不写入磁盘。</div>

    <div class="field">
      <label for="pwd-username" class="field-label">手机号 / 邮箱</label>
      <input
        id="pwd-username"
        v-model="username"
        class="input"
        autocomplete="username"
        placeholder="请输入 11 位手机号或邮箱"
        data-autofocus
      />
    </div>

    <div class="field">
      <label for="pwd-password" class="field-label">登录密码</label>
      <div class="pwd-row">
        <input
          id="pwd-password"
          v-model="password"
          class="input"
          :type="showPwd ? 'text' : 'password'"
          autocomplete="current-password"
          placeholder="请输入登录密码"
          @keyup.enter="submit"
        />
        <button type="button" class="icon-btn eye-btn" :aria-label="showPwd ? '隐藏登录密码' : '显示登录密码'" @click="showPwd = !showPwd">
          <EyeOff v-if="showPwd" :size="16" :stroke-width="1.75" />
          <Eye v-else :size="16" :stroke-width="1.75" />
        </button>
      </div>
    </div>

    <div v-if="smsRequired" class="sms-block">
      <div class="sms-hint">
        <MessageSquare :size="16" :stroke-width="1.75" />
        <span>{{ phoneTail ? `短信验证码已发送至你的手机（尾号 ${phoneTail}），请查收后填写` : (smsMessage || '短信验证码已发送，请查收后填写') }}</span>
      </div>
      <input
        ref="smsInputRef"
        v-model="smsCode"
        class="input"
        inputmode="numeric"
        maxlength="6"
        placeholder="6 位数字验证码"
        aria-label="短信验证码"
        data-testid="sms-code-input"
        @keyup.enter="submit"
      />
    </div>

    <p v-if="errorMsg" class="error-text">{{ errorMsg }}</p>

    <div class="submit-row">
      <span class="muted-text">{{ busy ? '正在登录，请稍候…' : '' }}</span>
      <button
        type="button"
        class="btn btn-primary"
        data-testid="login-submit-btn"
        :disabled="busy || !username.trim() || !password || (smsRequired && !smsCode.trim())"
        :data-loading="busy ? 'true' : undefined"
        @click="submit"
      >
        {{ busy ? '正在登录…' : '登录' }}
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
.info-bar {
  background: var(--info-bg);
  color: var(--info-ink);
  border-radius: var(--radius-sm);
  padding: var(--space-2) var(--space-3);
  font-size: var(--text-xs);
}
.field {
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
}
.field-label {
  font-size: var(--text-sm);
  color: var(--ink-secondary);
}
.pwd-row {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}
.eye-btn {
  border: 1px solid var(--border);
}
.sms-block {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}
.sms-hint {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-sm);
  background: var(--warning-bg);
  color: var(--warning-ink);
  font-size: var(--text-xs);
}
.submit-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-top: var(--space-2);
}
</style>
