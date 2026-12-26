import { computed, reactive } from 'vue';
import type { AccountSummary, AppStatus, LoginProgress, LoginStage, Quota, StorageDomain } from '../types/api';
import { authApi } from '../api/auth';
import { listenSafe } from '../api/client';
import { parseIpcError } from '../utils/error';
import { useUiStore } from './ui';
import type { UnlistenFn } from '@tauri-apps/api/event';

export type LoginTabKey = 'embedded' | 'auth' | 'password' | 'cookie';

interface AuthState {
  status: AppStatus | null;
  quota: Quota | null;
  loginDialogOpen: boolean;
  activeLoginTab: LoginTabKey;
  loginProgress: LoginProgress | null;
  loginError: string;
  smsRequired: boolean;
  smsMessage: string;
  riskCode: string;
  busy: boolean;
  statusError: string;
  /** F07：正在切换/移除的账号 key（空串表示没有账号操作在途），用于禁用菜单按钮 */
  accountBusyKey: string;
  accountError: string;
}

const state = reactive<AuthState>({
  status: null,
  quota: null,
  loginDialogOpen: false,
  activeLoginTab: 'embedded',
  loginProgress: null,
  loginError: '',
  smsRequired: false,
  smsMessage: '',
  riskCode: '',
  busy: false,
  statusError: '',
  accountBusyKey: '',
  accountError: '',
});

let listenersStarted = false;
const unlisteners: UnlistenFn[] = [];
let onLoginSuccessCallbacks: Array<() => void | Promise<void>> = [];
let onAccountChangedCallbacks: Array<() => void | Promise<void>> = [];
let lastNotifiedLoginAccount = '';

async function notifyLoginSuccessOnce(): Promise<void> {
  const account = state.status?.account || state.status?.accountMasked || '';
  const key = account || '__logged_in__';
  if (lastNotifiedLoginAccount === key) return;
  lastNotifiedLoginAccount = key;
  for (const cb of onLoginSuccessCallbacks) await cb();
  for (const cb of onAccountChangedCallbacks) await cb();
}

export function onAuthLoginSuccess(cb: () => void | Promise<void>): void {
  onLoginSuccessCallbacks.push(cb);
}

/**
 * F07：账号上下文发生变化后（登录到另一个账号、切换、移除当前账号、退出登录）调用，
 * 用于清理上一个账号的前端缓存视图；与「登录成功提示」解耦，退出登录时也会触发。
 */
export function onAuthAccountChanged(cb: () => void | Promise<void>): void {
  onAccountChangedCallbacks.push(cb);
}

async function notifyAccountChanged(): Promise<void> {
  for (const cb of onAccountChangedCallbacks) await cb();
}

async function handleProgressUpdate(p: LoginProgress): Promise<void> {
  const wasRunning = state.loginProgress?.running;
  state.loginProgress = p;
  if (p.done === true && !p.running) {
    const st = await authApi.getStatus().catch(() => null);
    if (st) {
      state.status = st;
      if (st.quota) state.quota = st.quota;
    }
    state.loginError = '';
    state.loginDialogOpen = false;
    useUiStore().pushToast({ type: 'success', message: '登录成功' });
    await notifyLoginSuccessOnce();
    return;
  }
  if (wasRunning && !p.running && !p.done && p.error) {
    state.loginError = parseIpcError(p.error).message;
  } else if (p.error) {
    state.loginError = parseIpcError(p.error).message;
  }
}

export function useAuthStore() {
  const loggedIn = computed(() => Boolean(state.status?.loggedIn));
  const accountMasked = computed(() => state.status?.accountMasked || '');
  const quota = computed<Quota | null>(() => state.quota || state.status?.quota || null);
  /** F07：已保存账号列表（后端实时状态镜像，不含任何凭据）。 */
  const accounts = computed<AccountSummary[]>(() => state.status?.accounts || []);
  const currentAccountKey = computed<string | null>(() => state.status?.currentAccountKey ?? null);

  const applyStatus = (st: AppStatus) => {
    state.status = st;
    if (st.quota) state.quota = st.quota;
    state.statusError = '';
  };

  const fetchStatus = async (): Promise<void> => {
    try {
      applyStatus(await authApi.getStatus());
    } catch (e) {
      state.statusError = parseIpcError(e).message;
    }
  };

  const fetchQuota = async (): Promise<void> => {
    if (!loggedIn.value) return;
    try {
      state.quota = await authApi.getQuota();
    } catch {
      // keep cached quota if any
    }
  };

  const refreshAfterAuth = async (st: AppStatus): Promise<void> => {
    applyStatus(st);
    state.loginError = '';
    state.smsRequired = false;
    state.smsMessage = '';
    state.riskCode = '';
    await fetchQuota();
    await notifyLoginSuccessOnce();
  };

  const openLoginDialog = (tab?: LoginTabKey) => {
    if (tab) state.activeLoginTab = tab;
    state.loginError = '';
    state.loginDialogOpen = true;
    void initLoginEvents();
    void authApi.getLoginProgress().then((p) => {
      state.loginProgress = p;
    }).catch(() => {});
  };

  const closeLoginDialog = () => {
    state.loginDialogOpen = false;
    state.smsRequired = false;
    state.smsMessage = '';
    state.loginError = '';
  };

  const initLoginEvents = async () => {
    if (listenersStarted) return;
    listenersStarted = true;
    const u = await listenSafe<LoginProgress>('login://status', (p) => {
      void handleProgressUpdate(p);
    });
    unlisteners.push(u);
  };

  const loginWithAuth = async (authorization: string): Promise<boolean> => {
    state.busy = true;
    state.loginError = '';
    try {
      const st = await authApi.loginWithAuthorization(authorization.trim());
      await refreshAfterAuth(st);
      state.loginDialogOpen = false;
      return true;
    } catch (e) {
      state.loginError = parseIpcError(e).message;
      return false;
    } finally {
      state.busy = false;
    }
  };

  const loginWithPwd = async (username: string, password: string, smsCode?: string | null): Promise<boolean> => {
    state.busy = true;
    state.loginError = '';
    try {
      const st = await authApi.loginWithPassword(username.trim(), password, smsCode || null);
      await refreshAfterAuth(st);
      state.loginDialogOpen = false;
      return true;
    } catch (e) {
      const parsed = parseIpcError(e);
      if (parsed.code === 'SMS_REQUIRED') {
        state.smsRequired = true;
        state.riskCode = parsed.riskCode || '';
        state.smsMessage = parsed.message;
        state.loginError = '';
      } else {
        state.loginError = parsed.message;
      }
      return false;
    } finally {
      state.busy = false;
    }
  };

  const loginWithCookie = async (mailCookies: string): Promise<boolean> => {
    state.busy = true;
    state.loginError = '';
    try {
      const st = await authApi.loginWithMailCookies(mailCookies.trim());
      await refreshAfterAuth(st);
      state.loginDialogOpen = false;
      return true;
    } catch (e) {
      state.loginError = parseIpcError(e).message;
      return false;
    } finally {
      state.busy = false;
    }
  };

  const importLegacy = async (): Promise<boolean> => {
    state.busy = true;
    state.loginError = '';
    try {
      const st = await authApi.importLegacyConfig();
      await refreshAfterAuth(st);
      state.loginDialogOpen = false;
      return true;
    } catch (e) {
      state.loginError = parseIpcError(e).message;
      return false;
    } finally {
      state.busy = false;
    }
  };

  const logout = async (): Promise<boolean> => {
    state.busy = true;
    try {
      await authApi.logout();
      state.status = null;
      state.quota = null;
      state.loginProgress = null;
      state.accountError = '';
      lastNotifiedLoginAccount = '';
      await notifyAccountChanged();
      return true;
    } catch (e) {
      state.loginError = parseIpcError(e).message;
      return false;
    } finally {
      state.busy = false;
    }
  };

  /**
   * F07：切换当前账号到另一个已保存账号。
   * 后端在存在未完成上传/下载（含暂停）时拒绝切换并返回可操作错误，本函数将其显示给用户，
   * 不会在失败时改动前端当前账号状态。成功后重新拉取新账号配额并通知视图层清理旧账号缓存。
   */
  const switchAccount = async (accountKey: string): Promise<boolean> => {
    if (!accountKey || state.accountBusyKey) return false;
    state.accountBusyKey = accountKey;
    state.accountError = '';
    try {
      const st = await authApi.switchAccount(accountKey);
      applyStatus(st);
      state.quota = st.quota ?? null;
      state.loginError = '';
      lastNotifiedLoginAccount = '';
      await fetchQuota();
      await notifyAccountChanged();
      return true;
    } catch (e) {
      state.accountError = parseIpcError(e).message;
      return false;
    } finally {
      state.accountBusyKey = '';
    }
  };

  /**
   * F07：移除一个已保存账号（只删除本机加密凭据，不影响云端数据）。
   * 移除当前账号时后端回退到另一个已保存账号（按最近使用），或回到未登录状态；
   * 返回的状态即为回退后的真实状态。
   */
  const removeAccount = async (accountKey: string): Promise<boolean> => {
    if (!accountKey || state.accountBusyKey) return false;
    state.accountBusyKey = accountKey;
    state.accountError = '';
    try {
      const st = await authApi.removeAccount(accountKey);
      applyStatus(st);
      state.quota = st.quota ?? null;
      if (!st.loggedIn) state.loginProgress = null;
      lastNotifiedLoginAccount = '';
      if (st.loggedIn) await fetchQuota();
      await notifyAccountChanged();
      return true;
    } catch (e) {
      state.accountError = parseIpcError(e).message;
      return false;
    } finally {
      state.accountBusyKey = '';
    }
  };

  const startLoginFlow = async (mode: 'embedded' | 'external'): Promise<void> => {
    state.loginError = '';
    try {
      state.loginProgress = mode === 'embedded' ? await authApi.loginEmbeddedStart() : await authApi.loginExternalStart();
    } catch (e) {
      state.loginError = parseIpcError(e).message;
    }
  };

  const cancelLoginFlow = async (mode?: 'embedded' | 'external' | null): Promise<void> => {
    const target = mode || state.loginProgress?.mode || 'embedded';
    try {
      if (target === 'external') await authApi.loginExternalCancel();
      else await authApi.loginEmbeddedCancel();
    } catch {
      // ignore
    }
  };

  const disposeListeners = () => {
    while (unlisteners.length) unlisteners.pop()?.();
    listenersStarted = false;
  };

  return {
    state,
    loggedIn,
    accountMasked,
    quota,
    accounts,
    currentAccountKey,
    setQuota: (q: Quota | null) => { state.quota = q; },
    loginStageOrder: (stage: LoginStage): number => {
      if (stage === 'opening') return 0;
      if (stage === 'waiting_browser' || stage === 'capturing') return 1;
      if (stage === 'verifying' || stage === 'success') return 2;
      return -1;
    },
    fetchStatus,
    fetchQuota,
    openLoginDialog,
    closeLoginDialog,
    initLoginEvents,
    loginWithAuth,
    loginWithPwd,
    loginWithCookie,
    importLegacy,
    logout,
    switchAccount,
    removeAccount,
    startLoginFlow,
    cancelLoginFlow,
    disposeListeners,
    domainOf: (): StorageDomain => state.status?.type || 'personal_new',
  };
}
