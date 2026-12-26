import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { AppStatus, AddDownloadsResult, FileItem } from '../types/api';
import { useFilesStore } from './files';
import { useAuthStore } from './auth';
import { useUiStore } from './ui';
import { downloadsApi } from '../api/downloads';
import { archiveApi } from '../api/archive';
import { buildItemMenu, runItemAction } from '../utils/fileMenu';

vi.mock('../api/client', () => ({
  invokeCmd: vi.fn(),
  listenSafe: vi.fn(async () => () => undefined),
  pickDirectory: vi.fn(),
  pickUploadFiles: vi.fn(async () => []),
  pickUploadFolders: vi.fn(async () => []),
  copyText: vi.fn(),
  openExternal: vi.fn(),
}));

vi.mock('../api/cloud', () => ({
  cloudApi: {
    listDir: vi.fn(),
    createFolder: vi.fn(async () => undefined),
    renameItem: vi.fn(async () => undefined),
    moveItems: vi.fn(),
    removeItems: vi.fn(),
    getDownloadUrl: vi.fn(),
    getDownloadUrlByPath: vi.fn(),
    shareList: vi.fn(),
    shareDownloadUrl: vi.fn(),
    openLocalPath: vi.fn(),
  },
}));

vi.mock('../api/downloads', () => ({
  downloadsApi: {
    listDownloads: vi.fn(async () => []),
    addCloudDownloads: vi.fn(),
    addUrlDownloads: vi.fn(),
    pauseDownload: vi.fn(async () => undefined),
    resumeDownload: vi.fn(async () => undefined),
    removeDownload: vi.fn(async () => undefined),
    retryDownload: vi.fn(),
    pauseAllDownloads: vi.fn(),
    resumeAllDownloads: vi.fn(),
    restartAria2Engine: vi.fn(),
    getDownloadEngineStatus: vi.fn(),
    getDownloadDir: vi.fn(async () => 'C:\\Downloads'),
    validateDownloadDir: vi.fn(),
    setDownloadDir: vi.fn(),
  },
}));

vi.mock('../api/archive', () => ({
  archiveApi: {
    addArchiveDownloads: vi.fn(),
    cancelArchiveDownload: vi.fn(),
  },
}));

vi.mock('../api/transfers', () => ({
  transfersApi: { enqueueUpload: vi.fn(async () => ({ taskIds: [] })) },
}));

function item(id: string, name: string, isDir = false): FileItem {
  return { id, name, isDir, size: isDir ? 0 : 100, created: '', updated: '2026-12-01', thumb: '' };
}

function makeStatus(loggedIn: boolean): AppStatus {
  return {
    loggedIn,
    accountMasked: loggedIn ? '138****8000' : '',
    account: '',
    type: 'personal_new',
    clientType: 'web',
    cloudId: '',
    hasMailCookies: false,
    personalHost: '',
    authExpiresAtMs: null,
    quota: null,
  };
}

function okResult(gid = 'gid-zip-1'): AddDownloadsResult {
  return { gids: [gid], failed: [] };
}

function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const toastText = (ui: ReturnType<typeof useUiStore>) => ui.state.toasts.map((t) => t.message).join('\n');

describe('F03 文件夹打包下载：入口动作 → 服务端打包 → aria2 入队', () => {
  const files = useFilesStore();
  const auth = useAuthStore();
  const ui = useUiStore();
  const folder = item('dir-a', '资料', true);
  const file = item('file-b', '说明.txt', false);

  beforeEach(() => {
    vi.clearAllMocks();
    ui.setSection('files');
    auth.state.status = makeStatus(true);
    ui.state.toasts.splice(0, ui.state.toasts.length);
    files.state.domain = 'personal_new';
    files.state.items = [];
    files.state.selectedIds = [];
    files.state.anchorId = null;
    files.state.downloadConfirmItems = [];
    files.state.downloadConfirmOpen = false;
    files.state.archiveJobs = [];
    files.state.share.items = [];
    files.state.share.error = '';
    vi.mocked(archiveApi.cancelArchiveDownload).mockResolvedValue(true);
  });

  it('右键单个文件夹：菜单显示“打包下载（ZIP）”且可用，点击后打开确认弹窗（不直接丢文件列表）', () => {
    const menu = buildItemMenu(folder);
    const dl = menu.find((m) => m.id === 'download');
    expect(dl?.label).toBe('打包下载（ZIP）');
    expect(dl?.disabled).toBe(false);
    expect(dl?.title).toContain('ZIP');

    runItemAction('download', folder);
    expect(files.state.downloadConfirmOpen).toBe(true);
    expect(files.state.downloadConfirmItems).toEqual([folder]);
    expect(archiveApi.addArchiveDownloads).not.toHaveBeenCalled();
    expect(downloadsApi.addCloudDownloads).not.toHaveBeenCalled();
    expect(ui.state.toasts.length).toBe(0);
  });

  it('确认后以所选目录调用打包 API：传 items + dir + requestId；成功后提示并跳转下载页、清空打包中状态', async () => {
    vi.mocked(archiveApi.addArchiveDownloads).mockResolvedValue(okResult());
    await files.downloadFiles([folder], 'D:\\Zips', true);

    expect(archiveApi.addArchiveDownloads).toHaveBeenCalledTimes(1);
    const [itemsArg, dirArg, requestId] = vi.mocked(archiveApi.addArchiveDownloads).mock.calls[0];
    expect(itemsArg).toEqual([folder]);
    expect(dirArg).toBe('D:\\Zips');
    expect(typeof requestId).toBe('string');
    expect(requestId.length).toBeGreaterThan(6);
    expect(downloadsApi.addCloudDownloads).not.toHaveBeenCalled();
    expect(files.state.archiveJobs).toEqual([]);
    expect(ui.state.activeSection).toBe('downloads');
    const toast = ui.state.toasts.find((t) => t.message === '已开始打包下载：资料.zip');
    expect(toast?.type).toBe('success');
    expect(toast?.actionKey).toBe('open-downloads');
  });

  it('未指定目录时向 API 传 null（由后端回落到默认下载目录）', async () => {
    vi.mocked(archiveApi.addArchiveDownloads).mockResolvedValue(okResult());
    await files.downloadFiles([folder]);
    expect(vi.mocked(archiveApi.addArchiveDownloads).mock.calls[0][1]).toBeNull();
  });

  it('多选含文件夹（文件夹 + 文件 + 嵌套文件夹）：确认项保留全部目标，打包请求按原顺序包含全部', async () => {
    const nested = item('dir-c', '相册', true);
    files.state.items = [folder, file, nested];
    files.state.selectedIds = ['dir-a', 'file-b', 'dir-c'];

    const dl = buildItemMenu(folder).find((m) => m.id === 'download');
    expect(dl?.label).toBe('打包下载（3 项，ZIP）');
    runItemAction('download', folder);
    expect(files.state.downloadConfirmOpen).toBe(true);
    expect(files.state.downloadConfirmItems).toEqual([folder, file, nested]);

    vi.mocked(archiveApi.addArchiveDownloads).mockResolvedValue(okResult());
    await files.downloadFiles(files.state.downloadConfirmItems, null, true);
    const [itemsArg] = vi.mocked(archiveApi.addArchiveDownloads).mock.calls[0];
    expect((itemsArg as FileItem[]).map((i) => i.id)).toEqual(['dir-a', 'file-b', 'dir-c']);
    expect(ui.state.toasts.some((t) => t.message === '已开始打包下载：资料等3项.zip')).toBe(true);
  });

  it('打包进行中：archiveJobs 显示“打包中”状态，入口被禁用；cancelArchive 调用取消 API 并进入取消中状态', async () => {
    const d = deferred<AddDownloadsResult>();
    vi.mocked(archiveApi.addArchiveDownloads).mockReturnValue(d.promise);
    files.state.selectedIds = ['dir-a'];
    const pending = files.downloadFiles([folder]);

    expect(files.state.archiveJobs.length).toBe(1);
    expect(files.state.archiveJobs[0].stage).toBe('packing');
    expect(files.state.archiveJobs[0].label).toBe('资料.zip');
    expect(files.archiveActive.value).toBe(true);
    expect(buildItemMenu(folder).find((m) => m.id === 'download')?.disabled).toBe(true);

    // 进行中再次发起会被拦截（不会重复打包）
    await files.downloadFiles([folder]);
    expect(archiveApi.addArchiveDownloads).toHaveBeenCalledTimes(1);
    expect(toastText(ui)).toContain('已有文件夹正在打包生成 ZIP');

    const requestId = files.state.archiveJobs[0].requestId;
    const accepted = await files.cancelArchive(requestId);
    expect(accepted).toBe(true);
    expect(archiveApi.cancelArchiveDownload).toHaveBeenCalledWith(requestId);
    expect(files.state.archiveJobs[0].stage).toBe('canceling');
    expect(buildItemMenu(folder).find((m) => m.id === 'download')?.disabled).toBe(true);

    // 后端轮询到取消标志 → 返回 ERR_ARCHIVE_CANCELED；前端按“已取消”提示并清理打包状态
    d.reject('ERR_ARCHIVE_CANCELED:已取消打包下载');
    await pending;
    expect(files.state.archiveJobs).toEqual([]);
    const cancelToast = ui.state.toasts.find((t) => t.message === '已取消打包：资料.zip');
    expect(cancelToast?.type).toBe('info');
    expect(ui.state.toasts.some((t) => t.message.includes('打包下载失败'))).toBe(false);
    expect(ui.state.activeSection).toBe('files');
  });

  it('任务已结束无法取消时：cancelArchive 返回 false 并把状态恢复为 packing，提示无需取消', async () => {
    const d = deferred<AddDownloadsResult>();
    vi.mocked(archiveApi.addArchiveDownloads).mockReturnValue(d.promise);
    const pending = files.downloadFiles([folder]);
    const requestId = files.state.archiveJobs[0].requestId;
    vi.mocked(archiveApi.cancelArchiveDownload).mockResolvedValueOnce(false);
    expect(await files.cancelArchive(requestId)).toBe(false);
    expect(files.state.archiveJobs[0].stage).toBe('packing');
    expect(toastText(ui)).toContain('打包任务已结束，无需取消');
    d.resolve(okResult());
    await pending;
    expect(files.state.archiveJobs).toEqual([]);
  });

  it('取消 API 抛错时恢复 packing 并提示取消打包失败', async () => {
    const d = deferred<AddDownloadsResult>();
    vi.mocked(archiveApi.addArchiveDownloads).mockReturnValue(d.promise);
    const pending = files.downloadFiles([folder]);
    const requestId = files.state.archiveJobs[0].requestId;
    vi.mocked(archiveApi.cancelArchiveDownload).mockRejectedValueOnce('ERR_NETWORK:连接中断');
    expect(await files.cancelArchive(requestId)).toBe(false);
    expect(files.state.archiveJobs[0].stage).toBe('packing');
    expect(toastText(ui)).toContain('取消打包失败：连接中断');
    d.resolve(okResult());
    await pending;
  });

  it('后端错误（超时/失败/空文件夹/未返回直链）如实透传为错误提示，清理打包状态且不跳转', async () => {
    vi.mocked(archiveApi.addArchiveDownloads).mockRejectedValueOnce('ERR_ARCHIVE_TIMEOUT:打包任务等待超时（300 秒）：已等待 300 秒，任务仍在生成中');
    await files.downloadFiles([folder], null, true);
    expect(files.state.archiveJobs).toEqual([]);
    expect(ui.state.activeSection).toBe('files');
    const toast = ui.state.toasts.find((t) => t.type === 'error');
    expect(toast?.message).toBe('打包下载失败：打包任务等待超时（300 秒）：已等待 300 秒，任务仍在生成中');
    expect(toast?.actionKey).toBeUndefined();

    ui.state.toasts.splice(0, ui.state.toasts.length);
    vi.mocked(archiveApi.addArchiveDownloads).mockRejectedValueOnce('ERR_ARCHIVE_EMPTY:文件夹为空或所选内容大小为 0，无法打包下载');
    await files.downloadFiles([folder]);
    expect(ui.state.toasts[0]?.message).toBe('打包下载失败：文件夹为空或所选内容大小为 0，无法打包下载');

    ui.state.toasts.splice(0, ui.state.toasts.length);
    vi.mocked(archiveApi.addArchiveDownloads).mockRejectedValueOnce('ERR_ARCHIVE_NO_TASK:打包接口未返回下载地址或任务 ID');
    await files.downloadFiles([folder]);
    expect(ui.state.toasts[0]?.message).toBe('打包下载失败：打包接口未返回下载地址或任务 ID');
  });

  it('API 返回空 gids 时提示打包任务未入队并清理状态', async () => {
    vi.mocked(archiveApi.addArchiveDownloads).mockResolvedValueOnce({ gids: [], failed: [{ path: '资料', error: 'ERR_TASK_START_FAILED:任务启动失败：aria2 未连接' }] });
    await files.downloadFiles([folder]);
    expect(files.state.archiveJobs).toEqual([]);
    expect(toastText(ui)).toContain('打包下载失败：任务启动失败：aria2 未连接');
  });

  it('回归：普通单文件/多文件下载保持原有直连 aria2 行为，不调用打包 API', async () => {
    vi.mocked(downloadsApi.addCloudDownloads).mockResolvedValue(okResult('gid-1'));
    runItemAction('download', file);
    await vi.waitFor(() => expect(downloadsApi.addCloudDownloads).toHaveBeenCalled());
    expect(files.state.downloadConfirmOpen).toBe(false);
    expect(archiveApi.addArchiveDownloads).not.toHaveBeenCalled();
    expect(downloadsApi.addCloudDownloads).toHaveBeenLastCalledWith([file], null);

    files.state.items = [file, item('file-c', 'b.bin')];
    files.state.selectedIds = ['file-b', 'file-c'];
    const dl = buildItemMenu(file).find((m) => m.id === 'download');
    expect(dl?.label).toBe('下载（2 项）');
    runItemAction('download', file);
    expect(files.state.downloadConfirmOpen).toBe(true);
    expect(files.state.downloadConfirmItems.map((i) => i.id)).toEqual(['file-b', 'file-c']);
    vi.mocked(downloadsApi.addCloudDownloads).mockResolvedValueOnce({ gids: ['gid-2', 'gid-3'], failed: [] });
    await files.downloadFiles(files.state.downloadConfirmItems);
    expect(archiveApi.addArchiveDownloads).not.toHaveBeenCalled();
    expect(ui.state.toasts.some((t) => t.message === '已加入下载管理（2 个任务）')).toBe(true);
  });

  it('分享视图中的文件夹不支持打包：菜单/动作给出明确提示且不打开确认框、不调用打包 API', async () => {
    ui.setSection('shares');
    files.state.domain = 'share';
    files.state.share.items = [folder];
    files.state.selectedIds = ['dir-a'];

    const dl = buildItemMenu(folder).find((m) => m.id === 'download');
    expect(dl?.title).toBe('分享内容暂不支持打包下载，请进入文件夹后选择文件下载');
    runItemAction('download', folder);
    expect(files.state.downloadConfirmOpen).toBe(false);
    expect(ui.state.toasts.some((t) => t.message === '分享内容暂不支持打包下载，请进入文件夹后选择文件下载')).toBe(true);

    ui.state.toasts.splice(0, ui.state.toasts.length);
    await files.downloadFiles([folder]);
    expect(archiveApi.addArchiveDownloads).not.toHaveBeenCalled();
    expect(ui.state.toasts.some((t) => t.type === 'info' && t.message.includes('分享内容暂不支持打包下载'))).toBe(true);
  });

  it('非 personal_new 存储域：文件夹打包被明确拒绝，提示仅支持 personal_new', async () => {
    files.state.domain = 'family';
    files.state.items = [folder];
    files.state.selectedIds = ['dir-a'];

    runItemAction('download', folder);
    expect(files.state.downloadConfirmOpen).toBe(false);
    expect(ui.state.toasts.some((t) => t.type === 'error' && t.message.includes('仅支持个人云新版（personal_new）'))).toBe(true);
    expect(buildItemMenu(folder).find((m) => m.id === 'download')?.title).toContain('仅支持个人云新版');

    ui.state.toasts.splice(0, ui.state.toasts.length);
    await files.downloadFiles([folder]);
    expect(archiveApi.addArchiveDownloads).not.toHaveBeenCalled();
    expect(ui.state.toasts.some((t) => t.type === 'error' && t.message.includes('家庭云'))).toBe(true);
  });

  it('未登录时不允许发起打包；空选择给出提示', async () => {
    auth.state.status = makeStatus(false);
    await files.downloadFiles([folder]);
    expect(archiveApi.addArchiveDownloads).not.toHaveBeenCalled();
    expect(ui.state.toasts.some((t) => t.message === '打包下载需要先登录账号')).toBe(true);

    ui.state.toasts.splice(0, ui.state.toasts.length);
    await files.downloadFiles([]);
    expect(ui.state.toasts[0]?.message).toBe('请选择要下载的文件或文件夹');
  });

  it('退出登录时清空打包中状态', () => {
    files.state.archiveJobs = [{ requestId: 'r1', label: 'x.zip', itemIds: ['dir-a'], stage: 'packing' }];
    files.resetAfterLogout();
    expect(files.state.archiveJobs).toEqual([]);
  });
});
