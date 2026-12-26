import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { AccountSummary, AppStatus } from '../types/api';
import { onAuthAccountChanged, useAuthStore } from './auth';
import { useUiStore } from './ui';
import { authApi } from '../api/auth';

vi.mock('../api/client', () => ({
  invokeCmd: vi.fn(),
  listenSafe: vi.fn(async () => () => {}),
}));

vi.mock('../api/auth', () => ({
  authApi: {
    getStatus: vi.fn(),
    getQuota: vi.fn(),
    switchAccount: vi.fn(),
    removeAccount: vi.fn(),
    listAccounts: vi.fn(),
    logout: vi.fn(),
    getLoginProgress: vi.fn(),
    loginWithAuthorization: vi.fn(),
  },
}));

const KEY_A = 'acct_aaaaaaaaaaaaaaaa';
const KEY_B = 'acct_bbbbbbbbbbbbbbbb';

function summary(key: string, masked: string, current: boolean): AccountSummary {
  return {
    accountKey: key,
    accountMasked: masked,
    isCurrent: current,
    hasMailCookies: key === KEY_B,
    updatedAtMs: 1,
    lastUsedAtMs: current ? 2 : 1,
  };
}

function makeStatus(loggedIn: boolean, current: string | null): AppStatus {
  const accounts = [summary(KEY_A, '138****8000', current === KEY_A), summary(KEY_B, '139****9000', current === KEY_B)];
  return {
    loggedIn,
    accountMasked: current === KEY_A ? '138****8000' : current === KEY_B ? '139****9000' : '',
    account: '',
    type: 'personal_new',
    clientType: 'web',
    cloudId: '',
    hasMailCookies: false,
    personalHost: '',
    authExpiresAtMs: null,
    quota: loggedIn ? { total: 100, used: 10, free: 90 } : null,
    accounts,
    currentAccountKey: current,
  };
}

/** 模块级回调在测试间共享：只注册一次，用计数器观察是否被触发。 */
const hookCalls = { success: 0, changed: 0 };
onAuthAccountChanged(() => {
  hookCalls.changed += 1;
});

describe('auth store F07 多账号切换与移除', () => {
  const auth = useAuthStore();

  beforeEach(() => {
    vi.clearAllMocks();
    hookCalls.changed = 0;
    hookCalls.success = 0;
    auth.state.status = null;
    auth.state.quota = null;
    auth.state.busy = false;
    auth.state.accountBusyKey = '';
    auth.state.accountError = '';
    auth.state.loginError = '';
    vi.mocked(authApi.getQuota).mockResolvedValue({ total: 200, used: 20, free: 180 });
  });

  it('switchAccount 成功后状态切到目标账号、重新拉取配额并触发账号变更回调', async () => {
    auth.state.status = makeStatus(true, KEY_A);
    vi.mocked(authApi.switchAccount).mockResolvedValueOnce(makeStatus(true, KEY_B));
    const ok = await auth.switchAccount(KEY_B);
    expect(ok).toBe(true);
    expect(authApi.switchAccount).toHaveBeenCalledWith(KEY_B);
    expect(auth.loggedIn.value).toBe(true);
    expect(auth.accountMasked.value).toBe('139****9000');
    expect(auth.currentAccountKey.value).toBe(KEY_B);
    expect(auth.state.quota).toEqual({ total: 200, used: 20, free: 180 });
    expect(auth.accounts.value.find((a) => a.isCurrent)?.accountKey).toBe(KEY_B);
    expect(hookCalls.changed).toBe(1);
    expect(auth.state.accountBusyKey).toBe('');
    expect(auth.state.accountError).toBe('');
  });

  it('存在未完成任务时后端拒绝切换：保持原账号状态并展示可操作错误', async () => {
    auth.state.status = makeStatus(true, KEY_A);
    vi.mocked(authApi.switchAccount).mockRejectedValueOnce(
      'ERR_ACCOUNT_TASKS_ACTIVE:无法切换账号：当前仍有未完成的上传或下载任务（含已暂停）。请先等待任务完成，或取消并移除任务后再试。',
    );
    const ok = await auth.switchAccount(KEY_B);
    expect(ok).toBe(false);
    expect(auth.currentAccountKey.value).toBe(KEY_A);
    expect(auth.state.status?.loggedIn).toBe(true);
    expect(auth.state.quota).toBeNull();
    expect(auth.state.accountError).toContain('未完成的上传或下载任务');
    expect(auth.state.accountError).not.toContain('ERR_ACCOUNT_TASKS_ACTIVE');
    expect(hookCalls.changed).toBe(0);
    expect(authApi.getQuota).not.toHaveBeenCalled();
    expect(auth.state.accountBusyKey).toBe('');
  });

  it('切换进行中重复点击被忽略（只发一次命令）', async () => {
    auth.state.status = makeStatus(true, KEY_A);
    let resolveSwitch: (s: AppStatus) => void = () => {};
    vi.mocked(authApi.switchAccount).mockImplementationOnce(
      () => new Promise<AppStatus>((resolve) => { resolveSwitch = resolve; }),
    );
    const first = auth.switchAccount(KEY_B);
    const second = await auth.switchAccount(KEY_B);
    expect(second).toBe(false);
    expect(auth.state.accountBusyKey).toBe(KEY_B);
    expect(authApi.switchAccount).toHaveBeenCalledTimes(1);
    resolveSwitch(makeStatus(true, KEY_B));
    expect(await first).toBe(true);
  });

  it('移除当前账号时回退到后端返回的另一个已保存账号', async () => {
    auth.state.status = makeStatus(true, KEY_A);
    vi.mocked(authApi.removeAccount).mockResolvedValueOnce(makeStatus(true, KEY_B));
    const ok = await auth.removeAccount(KEY_A);
    expect(ok).toBe(true);
    expect(authApi.removeAccount).toHaveBeenCalledWith(KEY_A);
    expect(auth.currentAccountKey.value).toBe(KEY_B);
    expect(auth.accountMasked.value).toBe('139****9000');
    expect(auth.state.quota).toEqual({ total: 200, used: 20, free: 180 });
    expect(hookCalls.changed).toBe(1);
  });

  it('移除最后一个（当前）账号后回到未登录状态并清空配额', async () => {
    auth.state.status = makeStatus(true, KEY_B);
    const st = makeStatus(false, null);
    st.accounts = [];
    vi.mocked(authApi.removeAccount).mockResolvedValueOnce(st);
    const ok = await auth.removeAccount(KEY_B);
    expect(ok).toBe(true);
    expect(auth.loggedIn.value).toBe(false);
    expect(auth.accountMasked.value).toBe('');
    expect(auth.state.quota).toBeNull();
    expect(auth.accounts.value).toEqual([]);
    expect(authApi.getQuota).not.toHaveBeenCalled();
    expect(hookCalls.changed).toBe(1);
  });

  it('移除当前账号遇活动任务被拒绝：账号状态与列表保持不变', async () => {
    auth.state.status = makeStatus(true, KEY_A);
    vi.mocked(authApi.removeAccount).mockRejectedValueOnce(
      'ERR_ACCOUNT_TASKS_ACTIVE:无法移除当前账号：当前仍有 1 个未完成的上传任务（含已暂停）。请先处理任务后再试。',
    );
    const ok = await auth.removeAccount(KEY_A);
    expect(ok).toBe(false);
    expect(auth.currentAccountKey.value).toBe(KEY_A);
    expect(auth.accounts.value).toHaveLength(2);
    expect(auth.state.accountError).toContain('未完成的上传任务');
    expect(hookCalls.changed).toBe(0);
  });

  it('退出登录只清空前端当前会话并触发账号变更回调，后端保留其他已保存账号', async () => {
    auth.state.status = makeStatus(true, KEY_A);
    vi.mocked(authApi.logout).mockResolvedValueOnce(undefined);
    const ok = await auth.logout();
    expect(ok).toBe(true);
    expect(auth.loggedIn.value).toBe(false);
    expect(auth.state.quota).toBeNull();
    expect(hookCalls.changed).toBe(1);
  });

  it('登出后重新登录同一账号仍会触发账号变更回调（去重标记已复位）', async () => {
    auth.state.status = makeStatus(true, KEY_A);
    vi.mocked(authApi.logout).mockResolvedValueOnce(undefined);
    await auth.logout();
    hookCalls.changed = 0;
    vi.mocked(authApi.loginWithAuthorization).mockResolvedValueOnce(makeStatus(true, KEY_A));
    const ok = await auth.loginWithAuth('dummy-synthetic-authorization-for-test');
    expect(ok).toBe(true);
    expect(hookCalls.changed).toBe(1);
    useUiStore().state.toasts.splice(0);
  });
});
