import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import type { UpdateActivity, UpdateSnapshot } from '../types/api';

const bus = vi.hoisted(() => ({
  handlers: [] as { event: string; fn: (payload: unknown) => void }[],
}));

vi.mock('../api/client', () => ({
  invokeCmd: vi.fn(),
  listenSafe: vi.fn(async (event: string, fn: (payload: unknown) => void) => {
    bus.handlers.push({ event, fn });
    return () => {
      bus.handlers = bus.handlers.filter((h) => h.fn !== fn);
    };
  }),
}));
vi.mock('../api/updater', () => ({
  updaterApi: {
    getStatus: vi.fn(),
    getActivity: vi.fn(),
    check: vi.fn(),
    download: vi.fn(),
    install: vi.fn(),
    restart: vi.fn(),
  },
}));
vi.mock('../api/transfers', () => ({
  transfersApi: { pauseTransfer: vi.fn(async () => undefined) },
}));
vi.mock('../api/downloads', () => ({
  downloadsApi: { pauseDownload: vi.fn(async () => undefined) },
}));

import { updaterApi } from '../api/updater';
import { transfersApi } from '../api/transfers';
import { downloadsApi } from '../api/downloads';
import { useUpdaterStore } from './updater';

const updater = useUpdaterStore();
const { state } = updater;

function snapshot(patch: Partial<UpdateSnapshot> = {}): UpdateSnapshot {
  return {
    currentVersion: '0.2.0',
    configured: true,
    phase: 'idle',
    update: null,
    progress: null,
    error: null,
    canCancel: false,
    ...patch,
  };
}

function noActivity(): UpdateActivity {
  return { uploadIds: [], downloadIds: [], uploads: 0, downloads: 0, total: 0 };
}

function activeActivity(): UpdateActivity {
  return {
    uploadIds: ['upload-1', 'upload-2'],
    downloadIds: ['download-1'],
    uploads: 2,
    downloads: 1,
    total: 3,
  };
}

function readySnapshot(): UpdateSnapshot {
  return snapshot({
    phase: 'readyToInstall',
    update: {
      currentVersion: '0.2.0',
      version: '0.3.0',
      notes: '修复若干问题',
      publishedAt: '2026-12-01T08:00:00Z',
    },
  });
}

function availableSnapshot(): UpdateSnapshot {
  return snapshot({
    phase: 'available',
    update: { currentVersion: '0.2.0', version: '0.3.0', notes: '更新说明' },
  });
}

function emit(event: string, payload: unknown): void {
  for (const handler of bus.handlers.filter((h) => h.event === event)) handler.fn(payload);
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function resetState(): void {
  state.dialogOpen = false;
  state.snapshot = snapshot();
  state.statusLoading = false;
  state.statusError = null;
  state.notice = null;
  state.checkPending = false;
  state.downloadPending = false;
  state.installPending = false;
  state.pausingTasks = false;
  state.activityLoading = false;
  state.restartPending = false;
  state.confirmOpen = false;
  state.confirmPurpose = 'install';
  state.activity = null;
}

beforeAll(async () => {
  await updater.init();
});

beforeEach(() => {
  vi.clearAllMocks();
  resetState();
  vi.mocked(updaterApi.getStatus).mockResolvedValue(snapshot());
  vi.mocked(updaterApi.getActivity).mockResolvedValue(noActivity());
  vi.mocked(updaterApi.check).mockResolvedValue(snapshot({ phase: 'upToDate' }));
  vi.mocked(updaterApi.download).mockResolvedValue(readySnapshot());
  vi.mocked(updaterApi.install).mockResolvedValue(snapshot({ phase: 'installing', update: readySnapshot().update }));
  vi.mocked(updaterApi.restart).mockResolvedValue(undefined);
  vi.mocked(transfersApi.pauseTransfer).mockResolvedValue(undefined);
  vi.mocked(downloadsApi.pauseDownload).mockResolvedValue(undefined);
});

describe('updater store：初始化、配置守卫与并发守卫', () => {
  it('初始化只绑定一次状态与进度事件，不主动发任何更新请求', async () => {
    await updater.init();
    await updater.init();
    expect(bus.handlers.map((h) => h.event)).toEqual(['update://status', 'update://progress']);
    expect(updaterApi.getStatus).not.toHaveBeenCalled();
    expect(updaterApi.check).not.toHaveBeenCalled();
  });

  it('未配置：展示真实 notConfigured 状态，检查/下载/安装都不会被调用', async () => {
    vi.mocked(updaterApi.getStatus).mockResolvedValue(
      snapshot({
        configured: false,
        phase: 'notConfigured',
        error: { code: 'ERR_UPDATE_NOT_CONFIGURED', message: '更新服务未配置', stage: 'config' },
      }),
    );
    await updater.openDialog();
    expect(state.dialogOpen).toBe(true);
    expect(state.snapshot.configured).toBe(false);
    expect(state.snapshot.phase).toBe('notConfigured');
    expect(state.snapshot.error?.code).toBe('ERR_UPDATE_NOT_CONFIGURED');
    await updater.check();
    await updater.download();
    await updater.beginInstall();
    expect(updaterApi.check).not.toHaveBeenCalled();
    expect(updaterApi.download).not.toHaveBeenCalled();
    expect(updaterApi.getActivity).not.toHaveBeenCalled();
  });

  it('检查返回配置错误（含非法公钥/非 HTTPS）时进入未配置态并给出脱敏消息', async () => {
    vi.mocked(updaterApi.check).mockRejectedValue(
      'ERR_UPDATE_CONFIG_INVALID: updater.plugins must not use insecure http endpoints',
    );
    await updater.openDialog();
    await updater.check();
    expect(state.snapshot.phase).toBe('notConfigured');
    expect(state.snapshot.configured).toBe(false);
    expect(state.snapshot.error).toEqual({
      code: 'ERR_UPDATE_CONFIG_INVALID',
      message: 'updater.plugins must not use insecure http endpoints',
      stage: 'check',
    });
    expect(state.checkPending).toBe(false);
  });

  it('读取状态失败单独呈现 statusError，不伪造 idle 成功', async () => {
    vi.mocked(updaterApi.getStatus).mockRejectedValue('ERR_UPDATE_STATUS: 读取更新状态失败');
    await updater.openDialog();
    expect(state.statusError?.code).toBe('ERR_UPDATE_STATUS');
    expect(state.statusError?.stage).toBe('status');
    expect(state.statusLoading).toBe(false);
    updater.closeDialog();
    expect(state.dialogOpen).toBe(false);
  });

  it('检查中防重入；可用更新完整字段透传', async () => {
    const pending = deferred<UpdateSnapshot>();
    vi.mocked(updaterApi.check).mockReturnValue(pending.promise);
    const first = updater.check();
    expect(state.snapshot.phase).toBe('checking');
    expect(state.checkPending).toBe(true);
    await updater.check();
    expect(updaterApi.check).toHaveBeenCalledTimes(1);
    const available = availableSnapshot();
    available.update = {
      ...available.update!,
      notes: '新增若干功能\n修复问题',
      publishedAt: '2026-12-20T10:00:00Z',
    };
    pending.resolve(available);
    await first;
    expect(state.snapshot.phase).toBe('available');
    expect(state.snapshot.update).toEqual(available.update);
    expect(state.checkPending).toBe(false);
    expect(state.notice).toBeNull();
  });

  it('已是最新与再次检查：upToDate 后仍允许显式重新检查', async () => {
    vi.mocked(updaterApi.getStatus).mockResolvedValue(snapshot({ phase: 'upToDate' }));
    await updater.openDialog();
    expect(state.snapshot.phase).toBe('upToDate');
    await updater.check();
    expect(updaterApi.check).toHaveBeenCalledTimes(1);
    expect(state.snapshot.phase).toBe('upToDate');
  });

  it('已下载待安装/安装中/待重启阶段不允许重新检查覆盖状态', async () => {
    for (const phase of ['readyToInstall', 'installing', 'installedPendingRestart'] as const) {
      state.snapshot = snapshot({ phase });
      await updater.check();
    }
    expect(updaterApi.check).not.toHaveBeenCalled();
  });

  it('后端 ERR_UPDATE_BUSY 不把已有的可用更新覆盖为失败', async () => {
    state.snapshot = availableSnapshot();
    vi.mocked(updaterApi.check).mockRejectedValue('ERR_UPDATE_BUSY: 更新操作正在进行');
    await updater.check();
    expect(state.snapshot.phase).toBe('available');
    expect(state.notice?.code).toBe('ERR_UPDATE_BUSY');
    expect(state.notice?.stage).toBe('check');
    expect(state.checkPending).toBe(false);
  });
});

describe('updater store：下载进度、取消语义与失败重试', () => {
  it('下载重入防护、仅展示真实字节/百分比，完成后进入待安装', async () => {
    state.snapshot = availableSnapshot();
    const pending = deferred<UpdateSnapshot>();
    vi.mocked(updaterApi.download).mockReturnValue(pending.promise);
    const first = updater.download();
    expect(state.snapshot.phase).toBe('downloading');
    expect(state.downloadPending).toBe(true);
    expect(state.snapshot.progress).toEqual({ downloadedBytes: 0, totalBytes: null, percent: null });
    await updater.download();
    expect(updaterApi.download).toHaveBeenCalledTimes(1);

    emit('update://progress', { downloadedBytes: 1536, totalBytes: 4096, percent: 37.5 });
    expect(state.snapshot.progress).toEqual({ downloadedBytes: 1536, totalBytes: 4096, percent: 37.5 });
    emit('update://progress', { downloadedBytes: 4096, totalBytes: null, percent: null });
    expect(state.snapshot.progress).toEqual({ downloadedBytes: 4096, totalBytes: null, percent: null });

    pending.resolve(readySnapshot());
    await first;
    expect(state.snapshot.phase).toBe('readyToInstall');
    expect(state.downloadPending).toBe(false);
    // 完成后迟到的进度事件或未知进度不会改写 Done 快照。
    emit('update://progress', { downloadedBytes: 1, totalBytes: 4096, percent: 0.02 });
    expect(state.snapshot.progress).toBeNull();
  });

  it('非下载阶段忽略进度；状态事件整体替换为后端权威快照', async () => {
    state.snapshot = availableSnapshot();
    emit('update://progress', { downloadedBytes: 99, totalBytes: 100, percent: 99 });
    expect(state.snapshot.progress).toBeNull();
    emit('update://status', snapshot({ phase: 'downloading', progress: { downloadedBytes: 100, totalBytes: 200, percent: 50 } }));
    expect(state.snapshot.progress?.percent).toBe(50);
    emit('update://status', readySnapshot());
    expect(state.snapshot.phase).toBe('readyToInstall');
    expect(state.snapshot.update?.version).toBe('0.3.0');
  });

  it('下载失败（HTTP/网络）保留原版本、清空进度并可重试下载', async () => {
    state.snapshot = availableSnapshot();
    vi.mocked(updaterApi.download).mockRejectedValueOnce('ERR_UPDATE_NETWORK: 下载更新失败：连接被服务器重置');
    await updater.download();
    expect(state.snapshot.phase).toBe('failed');
    expect(state.snapshot.error).toEqual({
      code: 'ERR_UPDATE_NETWORK',
      message: '下载更新失败：连接被服务器重置',
      stage: 'download',
    });
    expect(state.snapshot.progress).toBeNull();
    expect(state.snapshot.update?.version).toBe('0.3.0');
    expect(state.downloadPending).toBe(false);

    vi.mocked(updaterApi.download).mockResolvedValueOnce(readySnapshot());
    await updater.download();
    expect(updaterApi.download).toHaveBeenCalledTimes(2);
    expect(state.snapshot.phase).toBe('readyToInstall');
  });

  it('签名校验/安装包错误（插件已失败）映射为可重试失败，不把失败伪装成就绪', async () => {
    state.snapshot = availableSnapshot();
    const pending = deferred<UpdateSnapshot>();
    vi.mocked(updaterApi.download).mockReturnValue(pending.promise);
    const first = updater.download();
    emit('update://status', snapshot({
      phase: 'failed',
      error: { code: 'ERR_UPDATE_VERIFY_FAILED', message: '签名校验失败', stage: 'verify' },
    }));
    pending.reject('ERR_UPDATE_DOWNLOAD_FAILED: 下载或校验失败');
    await first;
    expect(state.snapshot.phase).toBe('failed');
    // 已由状态事件报告的具体验签错误优先于命令的通用包装错误。
    expect(state.snapshot.error?.code).toBe('ERR_UPDATE_VERIFY_FAILED');
  });

  it('未知错误也有可读消息；下载中关闭对话框被锁定', async () => {
    state.snapshot = availableSnapshot();
    state.dialogOpen = true;
    vi.mocked(updaterApi.download).mockRejectedValue(new Error('连接中断'));
    await updater.download();
    expect(state.snapshot.error?.code).toBe('ERR_UNKNOWN');
    expect(state.snapshot.error?.message).toBe('连接中断');
    state.snapshot = snapshot({ phase: 'downloading' });
    updater.closeDialog();
    expect(state.dialogOpen).toBe(true);
    emit('update://status', readySnapshot());
    updater.closeDialog();
    expect(state.dialogOpen).toBe(false);
  });

  it('检查失败可重试，重试成功后清除旧错误', async () => {
    vi.mocked(updaterApi.check)
      .mockRejectedValueOnce('ERR_UPDATE_CHECK_FAILED: 更新清单格式无效')
      .mockResolvedValueOnce(snapshot({ phase: 'upToDate' }));
    await updater.check();
    expect(state.snapshot.phase).toBe('failed');
    expect(state.snapshot.error?.stage).toBe('check');
    await updater.check();
    expect(state.snapshot.phase).toBe('upToDate');
    expect(state.snapshot.error).toBeNull();
    expect(state.checkPending).toBe(false);
  });
});

describe('updater store：活动任务确认、暂停协调与安装/重启', () => {
  it('待安装 -> 读取真实活动任务 -> 二次确认；明确继续后调用后端安装', async () => {
    state.snapshot = readySnapshot();
    state.dialogOpen = true;
    vi.mocked(updaterApi.getActivity).mockResolvedValue(activeActivity());
    await updater.beginInstall();
    expect(updaterApi.getActivity).toHaveBeenCalledTimes(1);
    expect(state.confirmOpen).toBe(true);
    expect(state.activity).toEqual(activeActivity());
    expect(updaterApi.install).not.toHaveBeenCalled();

    const pending = deferred<UpdateSnapshot>();
    vi.mocked(updaterApi.install).mockReturnValue(pending.promise);
    const first = updater.performInstall(true);
    expect(state.installPending).toBe(true);
    await updater.performInstall(true);
    await updater.beginInstall();
    expect(updaterApi.install).toHaveBeenCalledTimes(1);
    expect(updaterApi.install).toHaveBeenCalledWith(true);
    pending.resolve(snapshot({ phase: 'installing', update: readySnapshot().update }));
    await first;
    expect(state.confirmOpen).toBe(false);
    expect(state.activity).toBeNull();
    expect(state.snapshot.phase).toBe('installing');
    expect(state.installPending).toBe(false);
  });

  it('无活动任务时普通确认以 confirmActiveTasks=false 安装', async () => {
    state.snapshot = readySnapshot();
    await updater.beginInstall();
    expect(state.confirmOpen).toBe(true);
    expect(state.activity?.total).toBe(0);
    await updater.performInstall(false);
    expect(updaterApi.install).toHaveBeenCalledWith(false);
    expect(state.snapshot.phase).toBe('installing');
  });

  it('“暂停任务并继续”：逐个暂停现有队列任务，复查为零才安装', async () => {
    state.snapshot = readySnapshot();
    vi.mocked(updaterApi.getActivity)
      .mockResolvedValueOnce(activeActivity())
      .mockResolvedValueOnce(noActivity());
    await updater.beginInstall();
    await updater.pauseAndContinue();
    expect(transfersApi.pauseTransfer).toHaveBeenCalledTimes(2);
    expect(transfersApi.pauseTransfer).toHaveBeenNthCalledWith(1, 'upload-1');
    expect(transfersApi.pauseTransfer).toHaveBeenNthCalledWith(2, 'upload-2');
    expect(downloadsApi.pauseDownload).toHaveBeenCalledTimes(1);
    expect(downloadsApi.pauseDownload).toHaveBeenCalledWith('download-1');
    expect(updaterApi.getActivity).toHaveBeenCalledTimes(2);
    expect(updaterApi.install).toHaveBeenCalledWith(false);
    expect(state.pausingTasks).toBe(false);
    expect(state.confirmOpen).toBe(false);
    expect(state.snapshot.phase).toBe('installing');
  });

  it('暂停失败或复查仍有活动任务：阻断安装、保留确认与实际数量', async () => {
    state.snapshot = readySnapshot();
    vi.mocked(updaterApi.getActivity)
      .mockResolvedValueOnce(activeActivity())
      .mockResolvedValueOnce({ ...noActivity(), uploadIds: ['upload-2'], uploads: 1, total: 1 });
    vi.mocked(transfersApi.pauseTransfer).mockRejectedValueOnce(new Error('队列忙'));
    await updater.beginInstall();
    await updater.pauseAndContinue();
    expect(updaterApi.install).not.toHaveBeenCalled();
    expect(state.confirmOpen).toBe(true);
    expect(state.confirmOpen).toBe(true);
    expect(state.snapshot.phase).toBe('readyToInstall');
    expect(state.activity?.uploads).toBe(1);
    expect(state.activity?.downloads).toBe(0);
    expect(state.notice?.code).toBe('ERR_UPDATE_ACTIVE_TASKS');
    expect(state.notice?.message).toContain('1 个任务未能暂停');
    expect(state.notice?.message).toContain('仍有 1 个上传、0 个下载');
    expect(state.pausingTasks).toBe(false);
  });

  it('后端安装时复查到活动任务：保留旧版本、确认框不关闭并刷新数量', async () => {
    state.snapshot = readySnapshot();
    vi.mocked(updaterApi.getActivity)
      .mockResolvedValueOnce(activeActivity())
      .mockResolvedValueOnce({ ...noActivity(), downloadIds: ['download-1'], downloads: 1, total: 1 });
    vi.mocked(updaterApi.install).mockRejectedValueOnce('ERR_UPDATE_ACTIVE_TASKS: 检测到 1 个活动任务，尚未安装');
    await updater.beginInstall();
    await updater.performInstall(true);
    expect(updaterApi.install).toHaveBeenCalledWith(true);
    expect(state.snapshot.phase).toBe('readyToInstall');
    expect(state.confirmOpen).toBe(true);
    expect(state.activity?.uploads).toBe(0);
    expect(state.activity?.downloads).toBe(1);
    expect(state.notice?.code).toBe('ERR_UPDATE_ACTIVE_TASKS');
    expect(state.notice?.message).toBe('检测到 1 个活动任务，尚未安装');
    expect(state.installPending).toBe(false);
  });

  it('安装失败保留待安装包与旧版本，可重新确认重试安装', async () => {
    state.snapshot = readySnapshot();
    vi.mocked(updaterApi.install)
      .mockRejectedValueOnce('ERR_UPDATE_INSTALL_FAILED: 安装程序启动失败')
      .mockResolvedValueOnce(snapshot({ phase: 'installing', update: readySnapshot().update }));
    await updater.beginInstall();
    await updater.performInstall(false);
    expect(state.snapshot.phase).toBe('failed');
    expect(state.snapshot.error?.code).toBe('ERR_UPDATE_INSTALL_FAILED');
    expect(state.snapshot.error?.stage).toBe('install');
    expect(state.snapshot.update?.version).toBe('0.3.0');
    expect(state.confirmOpen).toBe(false);
    expect(state.activity).toBeNull();

    await updater.beginInstall();
    expect(state.confirmOpen).toBe(true);
    await updater.performInstall(false);
    expect(updaterApi.install).toHaveBeenCalledTimes(2);
    expect(state.snapshot.phase).toBe('installing');
  });

  it('安装期间不允许取消确认或丢弃状态；稍后按钮只关闭确认框', async () => {
    state.snapshot = readySnapshot();
    state.confirmOpen = true;
    state.activity = activeActivity();
    state.installPending = true;
    updater.cancelConfirm();
    updater.handleModalClose();
    expect(state.confirmOpen).toBe(true);
    state.installPending = false;
    updater.handleModalClose();
    expect(state.confirmOpen).toBe(false);
    expect(state.dialogOpen).toBe(false);
    expect(state.activity).toBeNull();
  });

  it('待重启：先读取真实活动任务再确认，继续后以防重入方式调用后端重启', async () => {
    state.snapshot = snapshot({ phase: 'installedPendingRestart', update: readySnapshot().update });
    state.dialogOpen = true;
    vi.mocked(updaterApi.getActivity).mockResolvedValue(activeActivity());
    await updater.beginRestart();
    expect(updaterApi.getActivity).toHaveBeenCalledTimes(1);
    expect(state.confirmOpen).toBe(true);
    expect(state.confirmPurpose).toBe('restart');
    expect(state.activity).toEqual(activeActivity());
    expect(updaterApi.restart).not.toHaveBeenCalled();

    const pending = deferred<void>();
    vi.mocked(updaterApi.restart).mockReturnValue(pending.promise);
    const first = updater.performConfirm(true);
    expect(state.restartPending).toBe(true);
    await updater.performConfirm(true);
    await updater.beginRestart();
    expect(updaterApi.getActivity).toHaveBeenCalledTimes(1);
    expect(updaterApi.restart).toHaveBeenCalledTimes(1);
    expect(updaterApi.restart).toHaveBeenCalledWith(true);
    pending.resolve();
    await first;
    expect(state.restartPending).toBe(false);
    expect(state.snapshot.phase).toBe('installedPendingRestart');
  });

  it('后端重启前复查到新活动任务：不重启，保留并刷新确认和数量', async () => {
    state.snapshot = snapshot({ phase: 'installedPendingRestart', update: readySnapshot().update });
    vi.mocked(updaterApi.getActivity)
      .mockResolvedValueOnce(activeActivity())
      .mockResolvedValueOnce({ ...noActivity(), downloadIds: ['download-2'], downloads: 1, total: 1 });
    vi.mocked(updaterApi.restart).mockRejectedValueOnce(
      'ERR_UPDATE_ACTIVE_TASKS: 检测到 1 个活动上传/下载任务，未确认前不会重启应用。',
    );
    await updater.beginRestart();
    await updater.performRestart(true);
    expect(updaterApi.restart).toHaveBeenCalledWith(true);
    expect(state.restartPending).toBe(false);
    expect(state.snapshot.phase).toBe('installedPendingRestart');
    expect(state.confirmOpen).toBe(true);
    expect(state.confirmPurpose).toBe('restart');
    expect(state.activity?.uploads).toBe(0);
    expect(state.activity?.downloads).toBe(1);
    expect(state.notice?.code).toBe('ERR_UPDATE_ACTIVE_TASKS');
    expect(state.notice?.stage).toBe('restart');
    expect(state.notice?.message).toContain('不会重启应用');
  });

  it('待重启时暂停并继续：逐个暂停现有队列任务，复查为零才以 false 重启', async () => {
    state.snapshot = snapshot({ phase: 'installedPendingRestart', update: readySnapshot().update });
    vi.mocked(updaterApi.getActivity)
      .mockResolvedValueOnce(activeActivity())
      .mockResolvedValueOnce(noActivity());
    await updater.beginRestart();
    await updater.pauseAndContinue();
    expect(transfersApi.pauseTransfer).toHaveBeenCalledTimes(2);
    expect(downloadsApi.pauseDownload).toHaveBeenCalledTimes(1);
    expect(updaterApi.getActivity).toHaveBeenCalledTimes(2);
    expect(updaterApi.restart).toHaveBeenCalledTimes(1);
    expect(updaterApi.restart).toHaveBeenCalledWith(false);
    expect(state.pausingTasks).toBe(false);
    expect(state.confirmOpen).toBe(false);
    expect(state.confirmPurpose).toBe('install');
    expect(state.snapshot.phase).toBe('installedPendingRestart');
  });

  it('重启命令失败可读提示、关闭确认后可重试；非待重启状态不调用后端', async () => {
    state.snapshot = snapshot({ phase: 'installedPendingRestart' });
    vi.mocked(updaterApi.restart).mockRejectedValueOnce('ERR_UPDATE_RESTART_FAILED: 重启应用失败');
    await updater.beginRestart();
    await updater.performConfirm(false);
    expect(state.notice?.code).toBe('ERR_UPDATE_RESTART_FAILED');
    expect(state.notice?.stage).toBe('restart');
    expect(state.notice?.message).toBe('重启应用失败');
    expect(state.snapshot.phase).toBe('installedPendingRestart');
    expect(state.confirmOpen).toBe(false);
    await updater.beginRestart();
    await updater.performConfirm(false);
    expect(updaterApi.restart).toHaveBeenCalledTimes(2);
    state.snapshot = readySnapshot();
    await updater.beginRestart();
    await updater.performRestart(false);
    expect(updaterApi.restart).toHaveBeenCalledTimes(2);
  });
});
