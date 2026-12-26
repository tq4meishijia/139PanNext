<script setup lang="ts">
/**
 * F07：多账号菜单。
 * - 列出全部已保存账号（仅脱敏账号，后端不下发任何凭据）
 * - 当前账号带「当前」标记；其他账号可一键切换（由后端重建客户端并清空旧账号缓存）
 * - 移除账号必须二次确认；移除当前账号时后端回退到其他已保存账号或未登录状态
 * - 添加账号 = 打开官方登录对话框重新走官方登录流程（不伪造扫码/密码）
 */
import { ref, watch } from 'vue';
import { ChevronDown, LogOut } from '@lucide/vue';
import AnchoredMenu from '../common/AnchoredMenu.vue';
import AccountList from './AccountList.vue';
import { useAuthStore } from '../../stores/auth';
import { useUiStore } from '../../stores/ui';
import type { AccountSummary } from '../../types/api';

const auth = useAuthStore();
const ui = useUiStore();

const btnRef = ref<HTMLButtonElement | null>(null);
const menuOpen = ref(false);
const pendingRemove = ref<AccountSummary | null>(null);

watch(menuOpen, (open) => {
  if (!open) pendingRemove.value = null;
});

function toggleMenu() {
  // 未登录且没有任何已保存账号：直接进入官方登录流程（保持旧的单一入口行为）
  if (!auth.loggedIn.value && auth.accounts.value.length === 0) {
    auth.openLoginDialog();
    return;
  }
  menuOpen.value = !menuOpen.value;
}

function openAddAccount() {
  menuOpen.value = false;
  auth.openLoginDialog();
}

function openLogout() {
  menuOpen.value = false;
  auth.openLoginDialog();
}

async function onSwitch(a: AccountSummary) {
  if (auth.state.accountBusyKey) return;
  const ok = await auth.switchAccount(a.accountKey);
  if (ok) {
    menuOpen.value = false;
    ui.pushToast({ type: 'success', message: `已切换到 ${a.accountMasked}` });
  } else {
    // 后端在存在未完成上传/下载（含已暂停）时拒绝切换，错误里带可操作提示
    ui.pushToast({ type: 'error', message: auth.state.accountError || '切换账号失败' });
  }
}

function askRemove(a: AccountSummary) {
  if (auth.state.accountBusyKey) return;
  pendingRemove.value = a;
}

async function confirmRemove() {
  const target = pendingRemove.value;
  if (!target || auth.state.accountBusyKey) return;
  const ok = await auth.removeAccount(target.accountKey);
  pendingRemove.value = null;
  if (ok) {
    menuOpen.value = false;
    const next = auth.loggedIn.value ? `，已切换到 ${auth.accountMasked.value}` : '，当前未登录';
    ui.pushToast({ type: 'success', message: `已移除已保存账号 ${target.accountMasked} 的本机凭据${next}` });
  } else {
    ui.pushToast({ type: 'error', message: auth.state.accountError || '移除账号失败' });
  }
}

</script>

<template>
  <div class="account-menu-root">
    <button
      ref="btnRef"
      type="button"
      class="account-btn"
      :class="{ 'account-logged': auth.loggedIn.value }"
      data-testid="login-entry-btn"
      aria-haspopup="menu"
      :aria-expanded="menuOpen"
      :title="auth.loggedIn.value ? '账号管理：切换 / 移除 / 添加账号' : '登录 / 切换已保存账号'"
      @click="toggleMenu"
    >
      <span class="status-dot" :class="{ online: auth.loggedIn.value }" />
      <span class="account-label">{{ auth.loggedIn.value ? auth.accountMasked.value : '登录' }}</span>
      <ChevronDown :size="14" :stroke-width="1.75" />
    </button>

    <AnchoredMenu :open="menuOpen" :anchor="btnRef" :min-width="296" align-right @close="menuOpen = false">
      <div v-if="pendingRemove" class="remove-confirm" role="alertdialog" aria-label="确认移除已保存账号">
        <div class="rc-title">移除已保存账号？</div>
        <p class="rc-text">
          将删除 <strong>{{ pendingRemove.accountMasked }}</strong> 在本机经 DPAPI 加密保存的登录凭据（含授权的 mail cookies 与该账号的域设置）。
          此操作不会影响云盘上的文件，也不会注销官方账号。
        </p>
        <p v-if="pendingRemove.isCurrent" class="rc-text rc-warn">
          这是当前账号：移除后会退出该账号并自动回退到最近使用的其他已保存账号；若没有其他账号则回到未登录状态。
        </p>
        <p v-if="pendingRemove.isCurrent" class="rc-text rc-warn">
          若该账号仍有未完成的上传/下载任务（含已暂停），后端会拒绝移除，请先处理任务。
        </p>
        <div class="rc-actions">
          <button
            type="button"
            class="btn btn-sm btn-secondary"
            data-testid="account-remove-cancel-btn"
            :disabled="Boolean(auth.state.accountBusyKey)"
            @click="pendingRemove = null"
          >
            取消
          </button>
          <button
            type="button"
            class="btn btn-sm btn-danger"
            data-testid="account-remove-confirm-btn"
            :disabled="Boolean(auth.state.accountBusyKey)"
            @click="confirmRemove"
          >
            {{ auth.state.accountBusyKey ? '处理中…' : '确认移除本机凭据' }}
          </button>
        </div>
      </div>

      <template v-else>
        <div class="menu-head">
          <span>账号管理</span>
          <span class="menu-count">已保存 {{ auth.accounts.value.length }} 个</span>
        </div>
        <p v-if="auth.accounts.value.length === 0" class="menu-empty">还没有已保存的账号。登录成功后会自动在本机加密保存。</p>
        <AccountList
          v-else
          :accounts="auth.accounts.value"
          :logged-in="auth.loggedIn.value"
          :busy-key="auth.state.accountBusyKey"
          :busy="auth.state.busy"
          @switch="onSwitch"
          @remove="askRemove"
        />

        <div class="menu-divider" />

        <button
          type="button"
          class="menu-item"
          role="menuitem"
          data-testid="account-add-btn"
          @click="openAddAccount"
        >
          <span>添加账号（重新登录）</span>
          <span class="menu-hint">官方登录流程</span>
        </button>
        <button
          v-if="auth.loggedIn.value"
          type="button"
          class="menu-item danger-text"
          role="menuitem"
          data-testid="account-logout-btn"
          @click="openLogout"
        >
          <span>退出当前账号（移除其本机凭据）</span>
          <LogOut :size="14" :stroke-width="1.75" />
        </button>
        <p class="menu-foot">切换前请先暂停并等待上传/下载结束；存在未完成任务（含已暂停）时不会切换，避免把 A 账号的任务用 B 账号凭据继续。</p>
      </template>
    </AnchoredMenu>
  </div>
</template>

<style scoped>
.account-menu-root {
  display: inline-flex;
}
.account-btn {
  height: 32px;
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  padding: 0 var(--space-3);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  background: var(--surface);
  color: var(--ink);
  font-size: var(--text-sm);
}
.account-btn:hover {
  background: var(--surface-hover);
}
.account-logged {
  background: var(--accent-soft);
  border-color: transparent;
  color: var(--accent-ink);
}
.status-dot {
  width: 6px;
  height: 6px;
  border-radius: var(--radius-full);
  background: var(--muted);
}
.status-dot.online {
  background: var(--success);
}
.account-label {
  max-width: 120px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.menu-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 4px var(--space-3) 6px;
  font-size: var(--text-sm);
  font-weight: 600;
  color: var(--ink);
}
.menu-count,
.menu-hint {
  font-size: var(--text-xs, 12px);
  font-weight: 400;
  color: var(--muted);
}
.menu-empty {
  margin: 0;
  padding: 4px var(--space-3) 8px;
  font-size: var(--text-xs, 12px);
  color: var(--muted);
  line-height: 1.5;
}
.menu-divider {
  height: 1px;
  margin: 6px 0;
  background: var(--border-subtle, var(--border));
}
.menu-item {
  width: 100%;
  height: 32px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  padding: 0 var(--space-3);
  border-radius: var(--radius-sm);
  font-size: var(--text-sm);
  color: var(--ink);
}
.menu-item:hover {
  background: var(--surface-hover);
}
.danger-text {
  color: var(--danger);
}
.menu-foot {
  margin: 6px 0 0;
  padding: 6px var(--space-3) 2px;
  border-top: 1px solid var(--border-subtle, var(--border));
  font-size: 11px;
  line-height: 1.5;
  color: var(--muted);
}
.remove-confirm {
  padding: 6px var(--space-3);
  font-size: var(--text-sm);
  color: var(--ink);
}
.rc-title {
  font-weight: 600;
  margin-bottom: 6px;
}
.rc-text {
  margin: 0 0 6px;
  font-size: 12px;
  line-height: 1.55;
  color: var(--muted);
}
.rc-warn {
  color: var(--danger);
}
.rc-actions {
  display: flex;
  justify-content: flex-end;
  gap: 6px;
  margin-top: 8px;
}
</style>
