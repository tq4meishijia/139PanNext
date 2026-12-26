import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { nextTick } from 'vue';
import type { AppStatus, FileItem, ListDirRequest, ListDirResult } from '../../types/api';
import { cloudApi } from '../../api/cloud';
import { downloadsApi } from '../../api/downloads';
import { transfersApi } from '../../api/transfers';
import { useAuthStore } from '../../stores/auth';
import { useFilesStore } from '../../stores/files';
import { useUiStore } from '../../stores/ui';
import { useDownloadStore } from '../../stores/downloads';
import { useTransferStore } from '../../stores/transfers';
import {
  __resetTabsForTests,
  accountKeyOf,
  applyScrollState,
  defaultFilesSnapshot,
  readScrollState,
  titleForWorkspace,
  useTabsStore,
  type TabWorkspaceState,
} from './tabStore';

vi.mock('../../api/client', () => ({
  invokeCmd: vi.fn(),
  listenSafe: vi.fn(async () => () => {}),
  pickDirectory: vi.fn(),
  pickUploadFiles: vi.fn(async () => []),
  pickUploadFolders: vi.fn(async () => []),
  copyText: vi.fn(),
  openExternal: vi.fn(),
}));

vi.mock('../../api/cloud', () => ({
  cloudApi: {
    listDir: vi.fn(),
    createFolder: vi.fn(async () => undefined),
    renameItem: vi.fn(async () => undefined),
    moveItems: vi.fn(),
    removeItems: vi.fn(),
    getDownloadUrl: vi.fn(),
    getDownloadUrlByPath: vi.fn(),
    shareList: vi.fn(async () => []),
    shareDownloadUrl: vi.fn(),
    openLocalPath: vi.fn(),
  },
}));

vi.mock('../../api/downloads', () => ({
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

vi.mock('../../api/transfers', () => ({
  transfersApi: {
    enqueueUpload: vi.fn(async () => ({ taskIds: [] })),
    cancelUpload: vi.fn(async () => undefined),
    retryUpload: vi.fn(),
    pauseUpload: vi.fn(),
    resumeUpload: vi.fn(),
    listUploads: vi.fn(async () => []),
  },
}));

const listDir = vi.mocked(cloudApi.listDir);

function item(id: string, name: string, isDir = false, size = 100): FileItem {
  return { id, name, isDir, size: isDir ? 0 : size, created: '', updated: '2026-12-01', thumb: '' };
}

const DOCS_DIR = item('d-docs', 'docs', true);
const SUB_DIR = item('d-sub', 'sub', true);
const ROOT_ITEMS = [DOCS_DIR, item('f-root', 'root.txt', false, 30)];
const DOCS_ITEMS = [item('f-a', 'a.txt', false, 10), SUB_DIR, item('f-b', 'b.md', false, 20)];
const SUB_ITEMS = [item('f-deep', 'deep.txt', false, 5)];
const FAMILY_ITEMS = [item('f-fam', 'fam.txt', false, 7)];

function makeStatus(loggedIn: boolean, account = 'acctA'): AppStatus {
  return {
    loggedIn,
    accountMasked: loggedIn ? '138****8000' : '',
    account: loggedIn ? account : '',
    type: 'personal_new',
    clientType: 'web',
    cloudId: '',
    hasMailCookies: false,
    personalHost: '',
    authExpiresAtMs: null,
    quota: null,
  };
}

function resultFor(req: ListDirRequest): ListDirResult {
  const path = req.path || '/';
  let items: FileItem[] = ROOT_ITEMS;
  if (req.domain === 'family') items = FAMILY_ITEMS;
  else if (path === '/docs') items = DOCS_ITEMS;
  else if (path === '/docs/sub') items = SUB_ITEMS;
  return { path, folderId: req.folderId || '', domain: req.domain ?? 'personal_new', items, quota: null };
}

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (v: T) => void;
  reject: (e?: unknown) => void;
}
function deferred<T>(): Deferred<T> {
  let resolve!: (v: T) => void;
  let reject!: (e?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const flush = () => new Promise<void>((r) => setTimeout(r, 0));

let auth = useAuthStore();
let files = useFilesStore();
let ui = useUiStore();
let downloads = useDownloadStore();
let transfers = useTransferStore();
let tabs = useTabsStore();

async function openDocs(): Promise<void> {
  await files.openItem(DOCS_DIR);
}

beforeEach(async () => {
  __resetTabsForTests();
  await nextTick();
  auth = useAuthStore();
  files = useFilesStore();
  ui = useUiStore();
  downloads = useDownloadStore();
  transfers = useTransferStore();
  tabs = useTabsStore();

  ui.setSection('files');
  ui.setViewMode('list');
  auth.state.status = makeStatus(true, 'acctA');
  await nextTick();
  files.resetAfterLogout();
  listDir.mockReset();
  listDir.mockImplementation(async (req: ListDirRequest) => resultFor(req));
  const dlMocks = Object.values(downloadsApi) as ReturnType<typeof vi.fn>[];
  const trMocks = Object.values(transfersApi) as ReturnType<typeof vi.fn>[];
  dlMocks.forEach((m) => m.mockClear());
  trMocks.forEach((m) => m.mockClear());
  downloads.state.tasks = [];
  transfers.state.uploadTasks = [];
  tabs.initTabs();
});

afterEach(() => {
  __resetTabsForTests();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('F20 多标签工作区 store', () => {
  it('初始化：单个标签，标题取当前域，空白快照不共享引用', () => {
    expect(tabs.state.ready).toBe(true);
    expect(tabs.state.tabs).toHaveLength(1);
    expect(tabs.state.activeId).toBe(tabs.state.tabs[0].id);
    expect(tabs.state.tabs[0].title).toBe('个人云新版');
    const a = defaultFilesSnapshot();
    const b = defaultFilesSnapshot();
    a.selectedIds.push('x');
    a.crumbs[0].name = 'changed';
    expect(b.selectedIds).toEqual([]);
    expect(b.crumbs[0].name).toBe('根目录');
    expect(a.history).not.toBe(b.history);
  });

  it('新建标签：插入到当前标签右侧、切到根目录并重新同步；原标签快照保留目录', async () => {
    await files.refresh();
    await openDocs();
    await nextTick();
    expect(files.currentPath.value).toBe('/docs');
    expect(tabs.state.tabs[0].title).toBe('docs');

    const newId = await tabs.createTab();
    expect(tabs.state.tabs).toHaveLength(2);
    expect(tabs.state.tabs.map((t) => t.id)).toEqual([tabs.state.tabs[0].id, newId]);
    expect(tabs.state.activeId).toBe(newId);
    expect(tabs.state.tabs[1].title).toBe('个人云新版');
    expect(ui.state.activeSection).toBe('files');
    expect(files.currentPath.value).toBe('/');
    expect(files.state.items.map((i) => i.id)).toEqual(['d-docs', 'f-root']);
    expect(files.state.loading).toBe(false);
    expect(files.state.error).toBeNull();
    // 第一个标签保存的是它离开时的 /docs，而不是新标签的根目录。
    expect(tabs.state.tabs[0].workspace.files.crumbs.at(-1)?.path).toBe('/docs');
    expect(tabs.state.tabs[0].workspace.files.items.map((i) => i.id)).toEqual(['f-a', 'd-sub', 'f-b']);
    expect(lastListCall()).toMatchObject({ path: '/', domain: 'personal_new' });
  });

  it('切换标签：恢复各自的功能视图、域、目录、筛选/排序、视图模式与选择（重新同步后只保留仍存在的 id）', async () => {
    await files.refresh();
    await openDocs();
    files.state.selectedIds = ['f-a', 'ghost-id'];
    files.state.anchorId = 'f-a';
    files.state.searchQuery = 'a';
    files.setSort('size'); // 切到大小排序时默认降序
    expect(files.state.sortKey).toBe('size');
    expect(files.state.sortDir).toBe('desc');
    ui.setViewMode('grid');
    files.state.renamingId = 'f-a';
    files.state.mkdirOpen = true;

    const tab1Id = tabs.state.tabs[0].id;
    const tab2Id = await tabs.createTab();
    // 新标签继承当前视图模式但不继承目录/选择/筛选。
    expect(ui.state.viewMode).toBe('grid');
    expect(files.state.searchQuery).toBe('');
    expect(files.state.selectedIds).toEqual([]);
    expect(files.state.renamingId).toBeNull();
    expect(files.state.mkdirOpen).toBe(false);

    await files.setDomain('family');
    ui.setViewMode('list');
    files.state.searchQuery = 'fam';
    files.state.selectedIds = ['f-fam'];
    ui.setSection('downloads');
    await nextTick();

    // 切回 tab1：回到个人云新版 /docs 的文件视图，刷新后选中的 f-a 仍在、过期的 ghost 被剔除。
    listDir.mockClear();
    await tabs.activateTab(tab1Id);
    expect(tabs.state.activeId).toBe(tab1Id);
    expect(ui.state.activeSection).toBe('files');
    expect(ui.state.viewMode).toBe('grid');
    expect(files.state.domain).toBe('personal_new');
    expect(files.currentPath.value).toBe('/docs');
    expect(files.state.items.map((i) => i.id)).toEqual(['f-a', 'd-sub', 'f-b']);
    expect(files.state.selectedIds).toEqual(['f-a']);
    expect(files.state.anchorId).toBe('f-a');
    expect(files.state.searchQuery).toBe('a');
    expect(files.state.sortKey).toBe('size');
    expect(files.state.sortDir).toBe('desc');
    expect(ui.state.viewMode).toBe('grid');
    expect(lastListCall()).toMatchObject({ path: '/docs', domain: 'personal_new' });
    // 切换后没有残留瞬态弹窗。
    expect(files.state.renamingId).toBeNull();
    expect(files.state.mkdirOpen).toBe(false);
    expect(tabs.state.tabs.find((t) => t.id === tab2Id)?.title).toBe('下载管理');

    // 切回 tab2：恢复家庭云域、下载管理视图、列表模式、筛选与选择；下载视图不重复拉取文件列表。
    listDir.mockClear();
    await tabs.activateTab(tab2Id);
    expect(ui.state.activeSection).toBe('downloads');
    expect(ui.state.viewMode).toBe('list');
    expect(files.state.domain).toBe('family');
    expect(files.currentPath.value).toBe('/');
    expect(files.state.items.map((i) => i.id)).toEqual(['f-fam']);
    expect(files.state.searchQuery).toBe('fam');
    expect(files.state.selectedIds).toEqual(['f-fam']);
    expect(listDir).not.toHaveBeenCalled();
  });

  it('分享视图作为标签独立恢复（域、功能视图、分享输入均隔离）', async () => {
    await files.refresh();
    files.state.domain = 'share';
    files.state.share.input = 'https://example.invalid/s/abc';
    files.state.share.passwordInput = 'p';
    ui.setSection('shares');
    const tab1Id = tabs.state.tabs[0].id;
    const tab2Id = await tabs.createTab();
    expect(ui.state.activeSection).toBe('files');
    expect(files.state.domain).toBe('personal_new');
    expect(files.state.share.input).toBe('');

    await tabs.activateTab(tab1Id);
    expect(ui.state.activeSection).toBe('shares');
    expect(files.state.domain).toBe('share');
    expect(files.state.share.input).toBe('https://example.invalid/s/abc');
    expect(files.state.share.passwordInput).toBe('p');

    await tabs.activateTab(tab2Id);
    expect(ui.state.activeSection).toBe('files');
    expect(files.state.domain).toBe('personal_new');
    expect(files.state.share.input).toBe('');
  });

  it('关闭标签：非活动标签直接移除；活动标签优先切到右侧邻居，无右侧则切左侧；唯一标签不可关闭', async () => {
    await files.refresh();
    const t1 = tabs.state.tabs[0].id;
    const t2 = await tabs.createTab();
    await openDocs();
    await nextTick();
    const t3 = await tabs.createTab();
    expect(tabs.state.activeId).toBe(t3);
    expect(tabs.state.tabs.map((t) => t.id)).toEqual([t1, t2, t3]);

    // 关闭非活动 t1：不影响当前标签。
    expect(await tabs.closeTab(t1)).toBe(true);
    expect(tabs.state.tabs.map((t) => t.id)).toEqual([t2, t3]);
    expect(tabs.state.activeId).toBe(t3);

    // 关闭活动且位于末尾的 t3：切到左侧 t2，并恢复它离开时的 /docs 目录。
    expect(await tabs.closeTab(t3)).toBe(true);
    expect(tabs.state.tabs.map((t) => t.id)).toEqual([t2]);
    expect(tabs.state.activeId).toBe(t2);
    expect(files.currentPath.value).toBe('/docs');
    expect(files.state.items.map((i) => i.id)).toEqual(['f-a', 'd-sub', 'f-b']);

    // 唯一标签不可关闭。
    expect(await tabs.closeTab(t2)).toBe(false);
    expect(tabs.state.tabs).toHaveLength(1);
    expect(await tabs.closeTab('not-a-tab')).toBe(false);
  });

  it('关闭中间的活动标签：切到右侧邻居', async () => {
    const t1 = tabs.state.tabs[0].id;
    const t2 = await tabs.createTab();
    const t3 = await tabs.createTab();
    await tabs.activateTab(t2);
    expect(tabs.state.activeId).toBe(t2);
    expect(await tabs.closeTab(t2)).toBe(true);
    expect(tabs.state.tabs.map((t) => t.id)).toEqual([t1, t3]);
    expect(tabs.state.activeId).toBe(t3);
    expect(ui.state.activeSection).toBe('files');
    expect(files.currentPath.value).toBe('/');
  });

  it('重排标签不改变活动标签、不触发数据重载；带边界钳制与非法 id 保护', async () => {
    const t1 = tabs.state.tabs[0].id;
    const t2 = await tabs.createTab();
    const t3 = await tabs.createTab();
    listDir.mockClear();

    expect(tabs.moveTab(t3, 0)).toBe(true);
    expect(tabs.state.tabs.map((t) => t.id)).toEqual([t3, t1, t2]);
    expect(tabs.state.activeId).toBe(t3);
    expect(tabs.moveTab(t3, 0)).toBe(false);
    expect(tabs.moveTab(t1, 99)).toBe(true);
    expect(tabs.state.tabs.map((t) => t.id)).toEqual([t3, t2, t1]);
    expect(tabs.moveTab('missing', 1)).toBe(false);
    expect(listDir).not.toHaveBeenCalled();
    expect(ui.state.activeSection).toBe('files');
    expect(ui.state.viewMode).toBe('list');
  });

  it('Ctrl+Tab 循环切换与 Ctrl+1..9 按序号直达', async () => {
    const t1 = tabs.state.tabs[0].id;
    const t2 = await tabs.createTab();
    const t3 = await tabs.createTab();
    expect(tabs.state.activeId).toBe(t3);

    expect(await tabs.cycleTab(1)).toBe(true);
    expect(tabs.state.activeId).toBe(t1);
    expect(await tabs.cycleTab(-1)).toBe(true);
    expect(tabs.state.activeId).toBe(t3);

    expect(await tabs.activateTabIndex(1)).toBe(true);
    expect(tabs.state.activeId).toBe(t2);
    expect(await tabs.activateTabIndex(1)).toBe(false);
    expect(await tabs.activateTabIndex(99)).toBe(false);
    expect(await tabs.activateTab('missing')).toBe(false);
  });

  it('旧标签的慢响应在切换后到达：不会写入当前标签的 items / loading / error', async () => {
    await files.refresh();
    await openDocs();
    const tab1 = tabs.state.tabs[0].id;
    const tab2 = await tabs.createTab();
    expect(tabs.state.activeId).toBe(tab2);
    expect(files.currentPath.value).toBe('/');

    const slow = deferred<ListDirResult>();
    let slowCalls = 0;
    listDir.mockImplementation(async (req: ListDirRequest) => {
      if (req.domain === 'personal_new' && req.path === '/docs') {
        slowCalls++;
        return slow.promise;
      }
      return resultFor(req);
    });

    const pActivateTab1 = tabs.activateTab(tab1);
    await flush();
    expect(slowCalls).toBe(1);
    expect(tabs.state.activeId).toBe(tab1);
    expect(files.state.loading).toBe(true);
    expect(files.currentPath.value).toBe('/docs');

    // 在 tab1 的刷新尚未返回时切回 tab2：tab2 重新同步根目录并完成。
    await tabs.activateTab(tab2);
    expect(tabs.state.activeId).toBe(tab2);
    expect(files.state.loading).toBe(false);
    expect(files.state.error).toBeNull();
    expect(files.state.items.map((i) => i.id)).toEqual(['d-docs', 'f-root']);
    expect(files.currentPath.value).toBe('/');

    // 现在 tab1 的旧响应才到达（且故意带着不同的数据）：必须被丢弃。
    slow.resolve({
      path: '/docs',
      folderId: 'd-docs',
      domain: 'personal_new',
      items: [item('stale-1', 'stale.txt'), item('stale-2', 'stale2.txt')],
      quota: null,
    });
    await pActivateTab1;
    expect(tabs.state.activeId).toBe(tab2);
    expect(files.currentPath.value).toBe('/');
    expect(files.state.items.map((i) => i.id)).toEqual(['d-docs', 'f-root']);
    expect(files.state.loading).toBe(false);
    expect(files.state.error).toBeNull();
    expect(tabs.state.tabs.find((t) => t.id === tab1)?.workspace.files.items.map((i) => i.id)).toEqual(['f-a', 'd-sub', 'f-b']);
  });

  it('旧标签的失败响应在切走后到达：错误只属于旧标签，不污染当前标签的列表/错误/loading', async () => {
    await files.refresh();
    await openDocs();
    const tab1 = tabs.state.tabs[0].id;
    const tab2 = await tabs.createTab();

    const slow = deferred<ListDirResult>();
    listDir.mockImplementation(async (req: ListDirRequest) => {
      if (req.domain === 'personal_new' && req.path === '/docs') return slow.promise;
      return resultFor(req);
    });

    const pActivateTab1 = tabs.activateTab(tab1);
    await flush();
    expect(tabs.state.activeId).toBe(tab1);
    expect(files.state.loading).toBe(true);

    await tabs.activateTab(tab2);
    expect(files.state.error).toBeNull();
    expect(files.state.items.map((i) => i.id)).toEqual(['d-docs', 'f-root']);

    slow.reject('ERR_NETWORK:网络连接中断，请稍后重试');
    await pActivateTab1;
    expect(tabs.state.activeId).toBe(tab2);
    expect(files.state.error).toBeNull();
    expect(files.state.items.map((i) => i.id)).toEqual(['d-docs', 'f-root']);
    expect(files.state.hasLoaded).toBe(true);
    expect(files.state.loading).toBe(false);
    expect(ui.state.activeSection).toBe('files');
  });

  it('停留在当前标签时刷新失败：记录错误，保留旧标签自己的已加载列表，不把空白/错误带到其它标签', async () => {
    await files.refresh();
    await openDocs();
    const tab1 = tabs.state.tabs[0].id;
    const tab2 = await tabs.createTab();
    listDir.mockClear();
    listDir.mockImplementation(async (req: ListDirRequest) => {
      if (req.domain === 'personal_new' && req.path === '/docs') throw 'ERR_NETWORK:后端暂时不可用';
      return resultFor(req);
    });
    await tabs.activateTab(tab1);
    expect(tabs.state.activeId).toBe(tab1);
    expect(files.state.error?.message).toBe('后端暂时不可用');
    expect(files.state.items.map((i) => i.id)).toEqual(['f-a', 'd-sub', 'f-b']);
    expect(files.state.loading).toBe(false);
    expect(files.state.selectedIds).toEqual([]);

    // 切回 tab2：没有错误，数据正常。
    await tabs.activateTab(tab2);
    expect(tabs.state.activeId).toBe(tab2);
    expect(files.state.error).toBeNull();
    expect(files.state.items.map((i) => i.id)).toEqual(['d-docs', 'f-root']);
    expect(ui.state.activeSection).toBe('files');
  });

  it('全局账号切换：丢弃旧账号的所有标签与数据，作废旧响应', async () => {
    await files.refresh();
    await openDocs();
    files.state.selectedIds = ['f-a'];
    files.state.searchQuery = 'a';
    await tabs.createTab();
    expect(tabs.state.tabs).toHaveLength(2);

    const oldResponse = deferred<ListDirResult>();
    listDir.mockImplementation(async () => oldResponse.promise);
    const oldRefresh = files.refresh();
    await flush();
    expect(files.state.loading).toBe(true);

    auth.state.status = makeStatus(true, 'acctB');
    await nextTick();
    expect(tabs.state.tabs).toHaveLength(1);
    expect(tabs.state.tabs[0].title).toBe('个人云新版');
    expect(ui.state.activeSection).toBe('files');
    expect(files.state.domain).toBe('personal_new');
    expect(files.currentPath.value).toBe('/');
    expect(files.state.items).toEqual([]);
    expect(files.state.hasLoaded).toBe(false);
    expect(files.state.error).toBeNull();
    expect(files.state.searchQuery).toBe('');
    expect(files.state.selectedIds).toEqual([]);
    expect(files.state.share.input).toBe('');
    expect(files.state.loading).toBe(false);

    // 旧账号在途响应即使成功返回也会被序号拦截。
    oldResponse.resolve({ path: '/docs', folderId: 'd-docs', domain: 'personal_new', items: DOCS_ITEMS, quota: null });
    await oldRefresh;
    expect(files.state.items).toEqual([]);
    expect(files.state.hasLoaded).toBe(false);
    expect(files.state.loading).toBe(false);
  });

  it('退出登录与同一账号状态刷新：退出清空为单标签；同一账号不重置已有标签', async () => {
    await files.refresh();
    await tabs.createTab();
    expect(tabs.state.tabs).toHaveLength(2);

    // 同一账号的状态对象更新（例如配额刷新）不应重置标签。
    auth.state.status = makeStatus(true, 'acctA');
    await nextTick();
    expect(tabs.state.tabs).toHaveLength(2);

    auth.state.status = makeStatus(false);
    await nextTick();
    expect(tabs.state.tabs).toHaveLength(1);
    expect(files.state.items).toEqual([]);
    expect(files.state.hasLoaded).toBe(false);
    expect(files.currentPath.value).toBe('/');
    expect(ui.state.activeSection).toBe('files');
  });

  it('账号 key 解析：回退账号掩码、未知账号兜底、未登录归为 anon', () => {
    expect(accountKeyOf(null)).toBe('anon');
    expect(accountKeyOf(makeStatus(false))).toBe('anon');
    expect(accountKeyOf({ ...makeStatus(true), account: '', accountMasked: '139****0001' })).toBe('acct:139****0001');
    expect(accountKeyOf({ ...makeStatus(true), account: '', accountMasked: '' })).toBe('acct:unknown');
    expect(accountKeyOf(makeStatus(true, 'A'))).not.toBe(accountKeyOf(makeStatus(true, 'B')));
  });

  it('关闭带传输的标签不取消应用级下载/上传队列（只丢弃标签快照）', async () => {
    const fakeDownloads = [{ gid: 'g1', status: 'running', fileName: 'big.zip' }];
    const fakeUploads = [{ id: 'u1', status: 'running', name: 'photo.jpg' }];
    // 活动标签处于下载管理视图，另有文件标签与上传视图标签。
    downloads.state.tasks = fakeDownloads as never;
    transfers.state.uploadTasks = fakeUploads as never;
    const dlTasksRef = downloads.state.tasks;
    const upTasksRef = transfers.state.uploadTasks;
    ui.setSection('downloads');
    const tab1 = tabs.state.tabs[0].id;
    const tab2 = await tabs.createTab();
    ui.setSection('uploads');
    await nextTick();
    const tab3 = await tabs.createTab();
    expect(tabs.state.tabs).toHaveLength(3);

    // 关闭当前（文件）标签、再关闭带着下载视图快照的标签。
    await tabs.closeTab(tab3);
    await tabs.activateTab(tab2);
    await tabs.closeTab(tab2);
    const dlMocks = Object.values(downloadsApi) as ReturnType<typeof vi.fn>[];
    const trMocks = Object.values(transfersApi) as ReturnType<typeof vi.fn>[];
    expect(dlMocks.every((m) => m.mock.calls.length === 0)).toBe(true);
    expect(trMocks.every((m) => m.mock.calls.length === 0)).toBe(true);
    expect(downloads.state.tasks).toBe(dlTasksRef);
    expect(transfers.state.uploadTasks).toBe(upTasksRef);
    expect(downloads.state.tasks).toHaveLength(1);
    expect(transfers.state.uploadTasks).toHaveLength(1);
    expect(downloads.state.tasks[0]?.gid).toBe('g1');
    expect(transfers.state.uploadTasks[0]?.id).toBe('u1');

    // 关闭最后一个活动标签后剩余标签自己的视图被恢复。
    expect(tabs.state.tabs.map((t) => t.id)).toEqual([tab1]);
    expect(ui.state.activeSection).toBe('downloads');
    expect(downloads.state.tasks).toBe(dlTasksRef);
    expect(transfers.state.uploadTasks).toBe(upTasksRef);
    expect(downloads.state.tasks[0]?.gid).toBe('g1');
    expect(transfers.state.uploadTasks[0]?.id).toBe('u1');
  });

  it('标题工具函数：下载/上传/分享/域根/子目录/空白名称兜底', () => {
    const base: TabWorkspaceState = { section: 'files', viewMode: 'list', files: defaultFilesSnapshot(), scroll: {} };
    expect(titleForWorkspace(base)).toBe('个人云新版');
    expect(titleForWorkspace({ ...base, section: 'downloads' })).toBe('下载管理');
    expect(titleForWorkspace({ ...base, section: 'uploads' })).toBe('上传任务');
    expect(titleForWorkspace({ ...base, section: 'shares' })).toBe('分享链接');
    expect(titleForWorkspace({ ...base, files: { ...base.files, domain: 'family' } })).toBe('家庭云');
    expect(
      titleForWorkspace({
        ...base,
        files: { ...base.files, domain: 'personal_new', crumbs: [{ name: '根目录', path: '/' }, { name: '照片', path: '/照片' }] },
      }),
    ).toBe('照片');
    expect(
      titleForWorkspace({
        ...base,
        files: { ...base.files, crumbs: [{ name: '根目录', path: '/' }, { name: '   ', path: '/x' }] },
      }),
    ).toBe('个人云新版');
  });

  it('滚动位置：从 [data-tab-scroll] 容器读取并在重新渲染后恢复', () => {
    const el: { dataset: Record<string, string>; scrollTop: number } = { dataset: { tabScroll: 'files' }, scrollTop: 240 };
    const other: { dataset: Record<string, string>; scrollTop: number } = { dataset: {}, scrollTop: 99 };
    const querySelectorAll = vi.fn(() => [el, other]);
    vi.stubGlobal('document', { querySelectorAll });
    expect(readScrollState()).toEqual({ files: 240 });
    const frames: Array<() => void> = [];
    vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
      frames.push(() => cb(0));
      return frames.length;
    });
    el.scrollTop = 0;
    applyScrollState({ files: 555, unknown: 1 });
    expect(el.scrollTop).toBe(0);
    while (frames.length) frames.shift()?.();
    expect(el.scrollTop).toBe(555);
    expect(other.scrollTop).toBe(99);
  });
});

function lastListCall(): Record<string, unknown> {
  const calls = listDir.mock.calls;
  expect(calls.length).toBeGreaterThan(0);
  return calls[calls.length - 1][0] as unknown as Record<string, unknown>;
}
