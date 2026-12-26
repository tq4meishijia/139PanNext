import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { AppStatus, DownloadTask, FileItem } from '../types/api';
import { useFilesStore } from './files';
import { useDownloadStore } from './downloads';
import { useAuthStore } from './auth';
import { useUiStore } from './ui';
import { cloudApi } from '../api/cloud';
import { downloadsApi } from '../api/downloads';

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

vi.mock('../api/transfers', () => ({
  transfersApi: {
    enqueueUpload: vi.fn(async () => ({ taskIds: [] })),
  },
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

function dl(gid: string, status: DownloadTask['status'], name = `${gid}.zip`): DownloadTask {
  return {
    gid,
    name,
    status,
    progress: status === 'complete' ? 1 : 0.25,
    totalBytes: 100,
    completedBytes: 25,
    speedBps: status === 'active' ? 2048 : 0,
    dir: 'C:\\dl',
    out: name,
    sourceKind: 'url',
    createdAt: Number(gid) || 1,
  };
}

describe('files store 面包屑下钻、域权限与分享清空', () => {
  const files = useFilesStore();
  const auth = useAuthStore();
  const ui = useUiStore();

  beforeEach(() => {
    vi.clearAllMocks();
    ui.setSection('files');
    auth.state.status = makeStatus(true);
    files.state.domain = 'personal_new';
    files.state.crumbs = [{ name: '根目录', path: '/' }];
    files.state.history = [];
    files.state.historyIndex = -1;
    files.state.items = [];
    files.state.hasLoaded = false;
    files.state.searchQuery = '';
    files.state.selectedIds = [];
    files.state.error = null;
    files.state.share = {
      ...files.state.share,
      input: '',
      passwordInput: '',
      linkId: '',
      items: [],
      submitted: false,
      error: '',
      hint: '',
    };
  });

  it('目录下钻传 folderId，面包屑回跳截断栈，前进后退恢复路径', async () => {
    const sub = item('dir-1', '工作', true);
    vi.mocked(cloudApi.listDir).mockResolvedValue({
      path: '/',
      folderId: 'root-id',
      domain: 'personal_new',
      items: [sub, item('f-1', 'a.txt')],
      quota: null,
    });
    await files.setDomain('personal_new');
    expect(files.currentPath.value).toBe('/');

    vi.mocked(cloudApi.listDir).mockResolvedValue({
      path: '/工作',
      folderId: 'dir-1',
      domain: 'personal_new',
      items: [item('inner', 'b.txt')],
      quota: null,
    });
    await files.openItem(sub);
    expect(files.state.crumbs).toHaveLength(2);
    expect(files.currentPath.value).toBe('/工作');
    expect(cloudApi.listDir).toHaveBeenLastCalledWith(expect.objectContaining({ folderId: 'dir-1' }));

    await files.openBreadcrumb(0);
    expect(files.state.crumbs).toHaveLength(1);
    expect(files.currentPath.value).toBe('/');

    await files.goBack();
    expect(files.currentPath.value).toBe('/工作');
    await files.goForward();
    expect(files.currentPath.value).toBe('/');
  });

  it('写权限矩阵：非 personal_new 或未登录禁用写入口', async () => {
    auth.state.status = makeStatus(true);
    await files.setDomain('personal');
    expect(files.canWrite.value).toBe(false);
    files.openMkdir();
    expect(files.state.mkdirOpen).toBe(false);

    await files.setDomain('personal_new');
    auth.state.status = makeStatus(false);
    expect(files.canWrite.value).toBe(false);
    auth.state.status = makeStatus(true);
    expect(files.canWrite.value).toBe(true);
  });

  it('批量删除部分失败时汇报成功/失败数并保留失败明细 Toast', async () => {
    vi.mocked(cloudApi.listDir).mockResolvedValue({
      path: '/',
      folderId: 'r',
      domain: 'personal_new',
      items: [item('a', 'a.txt'), item('b', 'b.txt')],
      quota: null,
    });
    await files.refresh();
    files.state.selectedIds = ['a', 'b'];
    vi.mocked(cloudApi.removeItems).mockResolvedValueOnce({
      total: 2,
      succeeded: 1,
      failed: [{ path: '/b.txt', error: 'ERR_API:拒绝访问' }],
    });
    const ok = await files.removeSelected();
    expect(ok).toBe(false);
    expect(cloudApi.removeItems).toHaveBeenCalledWith(['/a.txt', '/b.txt']);
    const lastToast = ui.state.toasts[ui.state.toasts.length - 1];
    expect(lastToast.type).toBe('warning');
    expect(lastToast.message).toContain('失败 1');
    expect(lastToast.details?.[0].reason).toBe('拒绝访问');
  });

  it('分享链接失败后清空列表绝不残留上次结果，目录下钻使用 nodeId 栈', async () => {
    ui.setSection('shares');
    files.state.share.linkId = 'oldid';
    files.state.share.items = [item('old', '旧文件.txt')];

    vi.mocked(cloudApi.shareList).mockResolvedValueOnce([item('sh1', '新分享目录', true)]);
    await files.openShare('newlink#pw12');
    expect(cloudApi.shareList).toHaveBeenLastCalledWith('newlink', 'pw12', 'root');
    expect(files.state.share.items.map((i) => i.id)).toEqual(['sh1']);
    expect(files.state.share.error).toBe('');

    vi.mocked(cloudApi.shareList).mockRejectedValueOnce('ERR_API:分享链接不存在或已取消');
    await files.openShare('brokenid');
    expect(files.state.share.items).toEqual([]);
    expect(files.state.share.error).toContain('分享链接不存在');

    vi.mocked(cloudApi.shareList).mockResolvedValueOnce([item('dir-node|pw|ca77', '子目录', true)]);
    await files.openShare('newlink#pw12');
    vi.mocked(cloudApi.shareList).mockResolvedValueOnce([]);
    await files.openShareDir(item('dir-node|pw|ca77', '子目录', true));
    expect(files.state.share.crumbs).toHaveLength(2);
    expect(cloudApi.shareList).toHaveBeenLastCalledWith('newlink', 'pw12', 'ca77');
  });
});

describe('downloads store 筛选、角标与移除', () => {
  const downloads = useDownloadStore();

  beforeEach(() => {
    downloads.state.tasks = [
      dl('1', 'active'),
      dl('2', 'waiting'),
      dl('3', 'complete'),
      dl('4', 'error', '损坏资源.mkv'),
      dl('5', 'removed'),
    ];
    downloads.state.filter = 'all';
    downloads.state.searchQuery = '';
    downloads.state.connectionLost = false;
    downloads.state.engineStatus = null;
  });

  it('侧边栏活动角标排除已完成与已移除任务', () => {
    expect(downloads.activeCount.value).toBe(2);
    expect(downloads.counts.value.complete).toBe(1);
    expect(downloads.counts.value.error).toBe(1);
    expect(downloads.counts.value.all).toBe(4);
  });

  it('分段筛选（下载中/已完成/异常）与任务名搜索', () => {
    downloads.state.filter = 'active';
    expect(downloads.filteredTasks.value.map((t) => t.gid)).toEqual(['1', '2']);
    downloads.state.filter = 'complete';
    expect(downloads.filteredTasks.value.map((t) => t.gid)).toEqual(['3']);
    downloads.state.filter = 'error';
    expect(downloads.filteredTasks.value.map((t) => t.gid)).toEqual(['4']);
    downloads.state.filter = 'all';
    downloads.state.searchQuery = 'MKV';
    expect(downloads.filteredTasks.value.map((t) => t.gid)).toEqual(['4']);
  });

  it('remove_download 只移除任务记录且本地视图同步移除', async () => {
    const ok = await downloads.remove('1');
    expect(ok).toBe(true);
    expect(downloadsApi.removeDownload).toHaveBeenCalledWith('1');
    expect(downloads.state.tasks.find((t) => t.gid === '1')).toBeUndefined();
  });
});

describe('回归：切域隔离、写权限守卫与下载事件竞态', () => {
  const files = useFilesStore();
  const auth = useAuthStore();
  const ui = useUiStore();
  const downloads = useDownloadStore();

  beforeEach(() => {
    vi.clearAllMocks();
    bus.handlers = [];
    auth.state.status = makeStatus(true);
    ui.setSection('files');
    files.state.domain = 'personal_new';
    files.state.crumbs = [{ name: '根目录', path: '/' }];
    files.state.history = [];
    files.state.historyIndex = -1;
    files.state.items = [];
    files.state.selectedIds = [];
    files.state.deleteItems = [];
    files.state.deleteOpen = false;
    files.state.moveCopyMode = null;
    files.state.treeCache = {};
    files.state.treeLoading = [];
    files.state.share = {
      ...files.state.share,
      linkId: '',
      password: '',
      items: [],
      submitted: false,
      error: '',
      loading: false,
    };
    downloads.state.tasks = [];
    downloads.state.connectionLost = false;
    downloads.state.engineStatus = null;
  });

  it('切域后旧域在途列表响应不会污染新域，且写弹窗被关闭', async () => {
    let resolveOld!: (v: { items: FileItem[]; folderId: string; quota: null; path: string; domain: 'personal_new' }) => void;
    vi.mocked(cloudApi.listDir).mockReturnValueOnce(new Promise((r) => { resolveOld = r; }));
    vi.mocked(cloudApi.listDir).mockResolvedValueOnce({
      items: [item('family-item', '家庭文件.txt')],
      folderId: 'fam',
      quota: null,
      path: '/',
      domain: 'family',
    });
    const pending = files.refresh();
    files.state.deleteOpen = true;
    files.state.deleteItems = [item('a', 'a.txt')];
    await files.setDomain('family');
    resolveOld({ items: [item('personal-secret', '个人文件.txt')], folderId: 'root', quota: null, path: '/', domain: 'personal_new' });
    await pending;
    expect(files.state.items.map((i) => i.name)).toEqual(['家庭文件.txt']);
    expect(files.state.deleteOpen).toBe(false);
    expect(files.state.deleteItems).toEqual([]);
  });

  it('只读域禁止移动/复制/删除', async () => {
    await files.setDomain('family');
    expect(files.canWrite.value).toBe(false);
    expect(await files.moveCopy([item('a', 'a.txt')], '/', false)).toBe(false);
    expect(await files.removeSelected()).toBe(false);
    expect(cloudApi.moveItems).not.toHaveBeenCalled();
    expect(cloudApi.removeItems).not.toHaveBeenCalled();
  });

  it('分享下载单项取链失败不影响其余文件，并汇总失败详情', async () => {
    ui.setSection('shares');
    files.state.share.linkId = 'L1';
    files.state.share.password = 'P1';
    vi.mocked(cloudApi.shareDownloadUrl)
      .mockResolvedValueOnce('https://cdn.example.com/a')
      .mockRejectedValueOnce('ERR_API:提取码错误');
    vi.mocked(downloadsApi.addUrlDownloads).mockResolvedValueOnce({
      gids: ['g1'],
      failed: [],
    });
    await files.downloadShareSelected([item('ca1', 'a.txt'), item('ca2', 'b.txt')]);
    expect(downloadsApi.addUrlDownloads).toHaveBeenCalledWith(['https://cdn.example.com/a'], null);
    const last = ui.state.toasts[ui.state.toasts.length - 1];
    expect(last.type).toBe('warning');
    expect(last.message).toContain('1 项失败');
    expect(last.details?.[0].reason).toContain('提取码错误');
  });

  it('downloads.init 中到达的 download://updated 不会被较慢的 listDownloads 快照覆盖', async () => {
    let resolveList!: (v: DownloadTask[]) => void;
    vi.mocked(downloadsApi.listDownloads).mockReturnValueOnce(new Promise((r) => { resolveList = r; }));
    vi.mocked(downloadsApi.getDownloadEngineStatus).mockResolvedValueOnce({
      state: 'running',
      message: '',
      updatedAtMs: 1,
    });
    const init = downloads.init();
    const updated = bus.handlers.find((h) => h.event === 'download://updated');
    expect(updated).toBeTruthy();
    updated!.fn([dl('9', 'active')]);
    resolveList([]);
    await init;
    expect(downloads.state.tasks.map((t) => t.gid)).toEqual(['9']);
    downloads.dispose();
  });
});
