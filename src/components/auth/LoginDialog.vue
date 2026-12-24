<script setup lang="ts">
import { ref } from 'vue';
import { LogOut } from '@lucide/vue';
import BaseModal from '../modals/BaseModal.vue';
import EmbeddedLoginPane from './tabs/EmbeddedLoginPane.vue';
import AuthImportPane from './tabs/AuthImportPane.vue';
import PasswordLoginPane from './tabs/PasswordLoginPane.vue';
import CookieLoginPane from './tabs/CookieLoginPane.vue';
import { useAuthStore, type LoginTabKey } from '../../stores/auth';
import { useFilesStore } from '../../stores/files';
import { useUiStore } from '../../stores/ui';

const auth = useAuthStore();
const files = useFilesStore();
const ui = useUiStore();

const logoutConfirm = ref(false);
const logoutBusy = ref(false);

const tabs: { key: LoginTabKey; label: string; testId: string }[] = [
  { key: 'embedded', label: '内嵌窗口登录（推荐）', testId: 'login-tab-embedded' },
  { key: 'auth', label: 'Authorization 导入', testId: 'login-tab-auth' },
  { key: 'password', label: '账号密码登录', testId: 'login-tab-password' },
  { key: 'cookie', label: '邮箱 Cookie 快登', testId: 'login-tab-cookie' },
];

function switchTab(key: LoginTabKey) {
  auth.state.activeLoginTab = key;
  auth.state.loginError = '';
  auth.state.smsRequired = false;
}

async function onAuthSubmit(authorization: string) {
  const ok = await auth.loginWithAuth(authorization);
  if (ok) {
    ui.pushToast({ type: 'success', message: '登录成功' });
    await files.refresh();
  }
}

async function onLegacyImport() {
  const ok = await auth.importLegacy();
  if (ok) {
    ui.pushToast({ type: 'success', message: '已从旧版配置导入并登录成功' });
    await files.refresh();
  }
}

async function onPwdSubmit(p: { username: string; password: string; smsCode?: string }) {
  const ok = await auth.loginWithPwd(p.username, p.password, p.smsCode || null);
  if (ok) {
    ui.pushToast({ type: 'success', message: '登录成功' });
    await files.refresh();
  }
}

async function onCookieSubmit(cookie: string) {
  const ok = await auth.loginWithCookie(cookie);
  if (ok) {
    ui.pushToast({ type: 'success', message: '登录成功' });
    await files.refresh();
  }
}

async function confirmLogout() {
  logoutBusy.value = true;
  const ok = await auth.logout();
  logoutBusy.value = false;
  if (ok) {
    logoutConfirm.value = false;
    files.resetAfterLogout();
    ui.pushToast({ type: 'success', message: '已退出登录并清除本机凭据' });
  } else {
    ui.pushToast({ type: 'error', message: auth.state.loginError || '退出登录失败' });
  }
}
</script>

<template>
  <BaseModal
    :open="auth.state.loginDialogOpen"
    title="登录中国移动云盘"
    :width="540"
    data-testid="login-dialog"
    close-label="关闭登录对话框"
    @close="auth.closeLoginDialog()"
  >
    <div class="login-content">
      <div v-if="auth.loggedIn.value" class="logged-banner">
        <div class="logged-info">
          <span class="online-dot" />
          <span>当前已登录：{{ auth.accountMasked.value }}</span>
        </div>
        <button type="button" class="btn btn-sm btn-danger-text" data-testid="logout-btn" @click="logoutConfirm = true">
          <LogOut :size="16" :stroke-width="1.75" />
          <span>退出登录（清除本机凭据）</span>
        </button>
      </div>

      <div v-if="logoutConfirm" class="logout-confirm-box" role="alert">
        <div class="lc-title">退出登录？</div>
        <p class="lc-text">将清除本机经 DPAPI 加密的登录凭据，正在进行的传输任务会取消。此操作不会影响云盘上的文件。</p>
        <div class="lc-actions">
          <button type="button" class="btn btn-sm btn-secondary" :disabled="logoutBusy" @click="logoutConfirm = false">取消</button>
          <button type="button" class="btn btn-sm btn-danger" data-testid="logout-confirm-btn" :disabled="logoutBusy" @click="confirmLogout">
            确认退出并清除凭据
          </button>
        </div>
      </div>

      <div class="login-tabs" role="tablist" aria-label="登录方式">
        <button
          v-for="t in tabs"
          :key="t.key"
          type="button"
          class="login-tab"
          :class="{ active: auth.state.activeLoginTab === t.key }"
          :data-testid="t.testId"
          role="tab"
          :aria-selected="auth.state.activeLoginTab === t.key"
          @click="switchTab(t.key)"
        >
          {{ t.label }}
        </button>
      </div>

      <div class="login-pane-wrap">
        <EmbeddedLoginPane
          v-if="auth.state.activeLoginTab === 'embedded'"
          :progress="auth.state.loginProgress"
          :error-msg="auth.state.loginError"
          @start="auth.startLoginFlow('embedded')"
          @cancel="auth.cancelLoginFlow('embedded')"
          @fallback-external="auth.startLoginFlow('external')"
        />
        <AuthImportPane
          v-else-if="auth.state.activeLoginTab === 'auth'"
          :busy="auth.state.busy"
          :error-msg="auth.state.loginError"
          @submit="onAuthSubmit"
          @import-legacy="onLegacyImport"
        />
        <PasswordLoginPane
          v-else-if="auth.state.activeLoginTab === 'password'"
          :busy="auth.state.busy"
          :sms-required="auth.state.smsRequired"
          :sms-message="auth.state.smsMessage"
          :error-msg="auth.state.loginError"
          @submit="onPwdSubmit"
        />
        <CookieLoginPane
          v-else
          :busy="auth.state.busy"
          :error-msg="auth.state.loginError"
          @submit="onCookieSubmit"
        />
      </div>
    </div>
  </BaseModal>
</template>

<style scoped>
.login-content {
  display: flex;
  flex-direction: column;
}
.logged-banner {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  padding: var(--space-3);
  background: var(--surface-inset);
  border-radius: var(--radius-md);
  margin-bottom: var(--space-3);
  font-size: var(--text-sm);
  color: var(--ink);
}
.logged-info {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}
.online-dot {
  width: 6px;
  height: 6px;
  border-radius: var(--radius-full);
  background: var(--success);
}
.logout-confirm-box {
  background: var(--danger-bg);
  color: var(--danger-ink);
  border-radius: var(--radius-md);
  padding: var(--space-3);
  margin-bottom: var(--space-3);
}
.lc-title {
  font-weight: 500;
  font-size: var(--text-sm);
}
.lc-text {
  margin: var(--space-1) 0 var(--space-2);
  font-size: var(--text-xs);
  line-height: var(--leading-body);
}
.lc-actions {
  display: flex;
  justify-content: flex-end;
  gap: var(--space-2);
}
.login-tabs {
  display: flex;
  align-items: center;
  gap: var(--space-4);
  height: 36px;
  border-bottom: 1px solid var(--border-subtle);
}
.login-tab {
  height: 36px;
  font-size: var(--text-sm);
  color: var(--ink-secondary);
  border-bottom: 2px solid transparent;
  margin-bottom: -1px;
  white-space: nowrap;
}
.login-tab:hover {
  color: var(--ink);
}
.login-tab.active {
  color: var(--accent-ink);
  border-bottom-color: var(--accent);
  font-weight: 500;
}
.login-pane-wrap {
  padding-top: var(--space-4);
}
</style>
