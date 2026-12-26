import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AppStatus, LoginProgress, TransferTask } from '../types/api';
import { useAuthStore } from './auth';
import { useTransferStore } from './transfers';
import { useUiStore } from './ui';
import { authApi } from '../api/auth';
import { transfersApi } from '../api/transfers';

const bus = vi.hoisted(() => ({
  handlers: [] as { event: string; fn: (payload: unknown) => void }[],
}));

vi.mock('../api/client', () => ({
  invokeCmd: vi.fn(),
  listenSafe: vi.fn(async (event: string, fn: (p: unknown) => void) => {
    bus.handlers.push({ event, fn });
    return () => {
      bus.handlers = bus.handlers.filter((h) => h.fn !== fn);
    };
  }),
  pickDirectory: vi.fn(),
  pickUploadFiles: vi.fn(async () => []),
  pickUploadFolders: vi.fn(async () => []),
  copyText: vi.fn(),
  openExternal: vi.fn(),
}));

vi.mock('../api/auth', () => ({
  authApi: {
    getStatus: vi.fn(),
    getQuota: vi.fn(),
    refreshSession: vi.fn(),
    appVersion: vi.fn(),
    loginEmbeddedStart: vi.fn(),
    loginEmbeddedCancel: vi.fn(),
    loginExternalStart: vi.fn(),
    loginExternalCancel: vi.fn(),
    getLoginProgress: vi.fn(),
    loginWithAuthorization: vi.fn(),
    loginWithPassword: vi.fn(),
    loginWithMailCookies: vi.fn(),
    logout: vi.fn(),
    importLegacyConfig: vi.fn(),
  },
}));

vi.mock('../api/transfers', () => ({
  transfersApi: {
    enqueueUpload: vi.fn(async () => ({ taskIds: ['t1'] })),
    enqueueDownloadBridge: vi.fn(),
    pauseTransfer: vi.fn(async () => undefined),
    resumeTransfer: vi.fn(async () => undefined),
    cancelTransfer: vi.fn(async () => undefined),
    retryTransfer: vi.fn(async () => undefined),
    clearCompletedTransfers: vi.fn(async () => undefined),
    listTransfers: vi.fn(async () => []),
    getTransferSettings: vi.fn(),
    setTransferSettings: vi.fn(),
  },
}));

function makeStatus(loggedIn = true): AppStatus {
  return {
    loggedIn,
    accountMasked: loggedIn ? '138****8000' : '',
    account: loggedIn ? '13800008000' : '',
    type: 'personal_new',
    clientType: 'web',
    cloudId: '',
    hasMailCookies: false,
    personalHost: 'caiyun.139.com',
    authExpiresAtMs: null,
    quota: null,
  };
}

function makeTransfer(id: string, status: TransferTask['status'], done = 0): TransferTask {
  return {
    id,
    kind: 'upload',
    name: `${id}.bin`,
    localPath: `C:\\${id}.bin`,
    remotePath: `/dir/${id}.bin`,
    totalBytes: 100,
    transferredBytes: done,
    status,
    speedBps: 1024,
    createdAt: 1,
    updatedAt: 2,
  };
}

describe('auth store 登录与短信风控流程', () => {
  const auth = useAuthStore();

  beforeEach(() => {
    vi.clearAllMocks();
    bus.handlers.length = 0;
    auth.state.status = null;
    auth.state.loginDialogOpen = true;
    auth.state.smsRequired = false;
    auth.state.smsMessage = '';
    auth.state.riskCode = '';
    auth.state.loginError = '';
    vi.mocked(authApi.getQuota).mockResolvedValue({ total: 100, used: 10, free: 90 });
  });

  afterEach(() => {
    useUiStore().state.toasts.splice(0);
  });

  it('login_with_password 首次遇 SMS_REQUIRED 展开验证码并暂存风控码，二次带码成功关闭弹窗', async () => {
    vi.mocked(authApi.loginWithPassword).mockRejectedValueOnce('SMS_REQUIRED:MW0016');
    const first = await auth.loginWithPwd('13800008000', 'secret-pass');
    expect(first).toBe(false);
    expect(auth.state.smsRequired).toBe(true);
    expect(auth.state.riskCode).toBe('MW0016');
    expect(auth.state.loginDialogOpen).toBe(true);
    expect(auth.state.loginError).toBe('');

    vi.mocked(authApi.loginWithPassword).mockResolvedValueOnce(makeStatus(true));
    const second = await auth.loginWithPwd('13800008000', 'secret-pass', '123456');
    expect(second).toBe(true);
    expect(authApi.loginWithPassword).toHaveBeenLastCalledWith('13800008000', 'secret-pass', '123456');
    expect(auth.state.smsRequired).toBe(false);
    expect(auth.state.loginDialogOpen).toBe(false);
    expect(auth.loggedIn.value).toBe(true);
  });

  it('普通 ERR_AUTH 错误页内显示中文原因且不关闭弹窗', async () => {
    vi.mocked(authApi.loginWithPassword).mockRejectedValueOnce('ERR_AUTH:用户名或密码错误');
    const ok = await auth.loginWithPwd('13800008000', 'bad');
    expect(ok).toBe(false);
    expect(auth.state.smsRequired).toBe(false);
    expect(auth.state.loginError).toBe('用户名或密码错误');
    expect(auth.state.loginDialogOpen).toBe(true);
  });

  it('login://status 事件 done=true 时自动刷新状态并关闭登录框', async () => {
    await auth.initLoginEvents();
    auth.state.loginDialogOpen = true;
    vi.mocked(authApi.getStatus).mockResolvedValueOnce(makeStatus(true));
    const p: LoginProgress = { running: false, mode: 'embedded', stage: 'success', message: 'ok', done: true, error: null };
    for (const h of [...bus.handlers]) {
      if (h.event === 'login://status') h.fn(p);
    }
    await new Promise((r) => setTimeout(r, 10));
    expect(auth.loggedIn.value).toBe(true);
    expect(auth.state.loginDialogOpen).toBe(false);
  });

  it('退出登录清空会话状态与配额', async () => {
    auth.state.status = makeStatus(true);
    vi.mocked(authApi.logout).mockResolvedValueOnce(undefined);
    const ok = await auth.logout();
    expect(ok).toBe(true);
    expect(auth.loggedIn.value).toBe(false);
    expect(auth.quota.value).toBeNull();
  });
});

describe('transfers store 上传事件增量合并', () => {
  it('transfer://updated 按 task.id 原地更新或插入，不产生重复行', async () => {
    const uploads = useTransferStore();
    vi.mocked(transfersApi.listTransfers).mockResolvedValueOnce([makeTransfer('t1', 'running', 10)]);
    await uploads.init();

    const emitters = bus.handlers.filter((h) => h.event === 'transfer://updated');
    expect(emitters.length).toBeGreaterThan(0);
    emitters[0].fn({ task: makeTransfer('t1', 'running', 60) });
    expect(uploads.state.uploadTasks).toHaveLength(1);
    expect(uploads.state.uploadTasks[0].transferredBytes).toBe(60);

    emitters[0].fn({ task: makeTransfer('t2', 'queued', 0) });
    expect(uploads.state.uploadTasks).toHaveLength(2);
    expect(uploads.activeUploads.value).toBe(2);

    await uploads.action('pause', 't1');
    expect(transfersApi.pauseTransfer).toHaveBeenCalledWith('t1');
    uploads.dispose();
  });

  it('init 先注册监听：快照晚到时不回滚已到达的 transfer://updated 进度，也不丢快照中的其它任务', async () => {
    const uploads = useTransferStore();
    uploads.dispose();
    uploads.state.uploadTasks = [];
    let resolveSnapshot: (tasks: TransferTask[]) => void = () => {};
    vi.mocked(transfersApi.listTransfers).mockImplementationOnce(
      () => new Promise<TransferTask[]>((resolve) => { resolveSnapshot = resolve; }),
    );
    const pending = uploads.init();
    await vi.waitFor(() => expect(bus.handlers.some((h) => h.event === 'transfer://updated')).toBe(true));
    const handler = bus.handlers.find((h) => h.event === 'transfer://updated')!;

    // 快照尚未返回时事件先到：进度 60 必须保留
    handler.fn({ task: makeTransfer('t1', 'running', 60) });
    expect(uploads.state.uploadTasks).toHaveLength(1);
    resolveSnapshot([makeTransfer('t1', 'running', 10), makeTransfer('t2', 'queued', 0)]);
    await pending;

    expect(uploads.state.loading).toBe(false);
    expect(uploads.state.uploadTasks.map((t) => t.id).sort()).toEqual(['t1', 't2']);
    expect(uploads.state.uploadTasks.find((t) => t.id === 't1')?.transferredBytes).toBe(60);
    uploads.dispose();
  });
});
