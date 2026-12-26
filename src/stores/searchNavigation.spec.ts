import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { AppStatus, FileItem, ListDirResult, SearchFileItem, StorageDomain } from '../types/api';
import { useFilesStore } from './files';
import { useSearchStore } from './search';
import { useAuthStore } from './auth';
import { useUiStore } from './ui';
import { cloudApi } from '../api/cloud';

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
    searchFiles: vi.fn(),
    createFolder: vi.fn(async () => undefined),
    renameItem: vi.fn(async () => undefined),
    moveItems: vi.fn(),
    removeItems: vi.fn(),
    getDownloadUrl: vi.fn(async () => 'https://dl.example/x'),
    getDownloadUrlByPath: vi.fn(),
    shareList: vi.fn(),
    shareDownloadUrl: vi.fn(),
    openLocalPath: vi.fn(),
  },
}));

vi.mock('../api/downloads', () => ({
  downloadsApi: {
    listDownloads: vi.fn(async () => []),
    addCloudDownloads: vi.fn(async () => ({ taskIds: [] })),
    addUrlDownloads: vi.fn(async () => []),
    pauseDownload: vi.fn(async () => undefined),
    resumeDownload: vi.fn(async () => undefined),
    removeDownload: vi.fn(async () => undefined),
    retryDownload: vi.fn(async () => undefined),
    pauseAllDownloads: vi.fn(async () => undefined),
    resumeAllDownloads: vi.fn(async () => undefined),
    restartAria2Engine: vi.fn(async () => undefined),
    getDownloadEngineStatus: vi.fn(async () => ({ running: false, version: '', missing: false })),
    getDownloadDir: vi.fn(async () => 'C:\\Downloads'),
    validateDownloadDir: vi.fn(async () => undefined),
    setDownloadDir: vi.fn(async () => undefined),
  },
}));

function makeStatus(loggedIn: boolean): AppStatus {
  return {
    loggedIn,
    accountMasked: '138****0000',
    account: loggedIn ? '13800000000' : '',
    type: 'personal_new',
    clientType: 'web',
    cloudId: '',
    hasMailCookies: false,
    personalHost: '',
    authExpiresAtMs: 0,
    quota: null,
  };
}

const listDir = vi.mocked(cloudApi.listDir);
const getDownloadUrl = vi.mocked(cloudApi.getDownloadUrl);

function dirItem(id: string, name: string): FileItem {
  return { id, name, isDir: true, size: 0, created: '', updated: '', thumb: '', path: `/${name}` };
}

function fileItem(id: string, name: string): FileItem {
  return { id, name, isDir: false, size: 123, created: '', updated: '', thumb: '', path: `/${name}` };
}

function searchItem(id: string, over: Partial<SearchFileItem> = {}): SearchFileItem {
  return {
    id,
    name: `${id}.bin`,
    isDir: false,
    type: '1',
    category: 'file',
    parentFileId: 'root',
    namePath: `/${id}.bin`,
    idPath: `/root/${id}`,
    size: 10,
    updated: '',
    ...over,
  };
}

function listOk(items: FileItem[], folderId = 'root-id', domain: StorageDomain = 'personal_new'): ListDirResult {
  return { path: '/', folderId, domain, items, quota: null };
}

describe('F05 搜索结果的目录导航与状态保留', () => {
  const files = useFilesStore();
  const search = useSearchStore();
  const auth = useAuthStore();
  const ui = useUiStore();

  beforeEach(() => {
    vi.clearAllMocks();
    ui.setSection('files');
    auth.state.status = makeStatus(true);
    search.close();
    Object.assign(files.state, {
      domain: 'personal_new',
      cloudId: '',
      crumbs: [{ name: '根目录', path: '/' }],
      history: [],
      historyIndex: -1,
      items: [],
      hasLoaded: false,
      searchQuery: '',
      selectedIds: [],
      anchorId: null,
      renamingId: null,
      error: null,
      treeCache: {},
      treeExpanded: ['root'],
      sortKey: 'name',
      sortDir: 'asc',
    });
  });

  it('打开搜索结果中的文件夹：以其 fileId 作为 folderId 列出目录并切到 files 区', async () => {
    const dir = dirItem('dir-9', '相册');
    listDir.mockResolvedValue(listOk([fileItem('c1', '合影.jpg')], 'dir-9'));
    await files.openSearchResult(
      searchItem('dir-9', {
        name: '相册',
        isDir: true,
        type: '2',
        category: 'folder',
        namePath: '/相册',
        idPath: '/dir-9',
        parentFileId: 'root',
      }),
    );
    expect(listDir).toHaveBeenNthCalledWith(1, {
      path: '/相册',
      folderId: 'dir-9',
      domain: 'personal_new',
      cloudId: null,
    });
    expect(files.state.crumbs.map((c) => c.name)).toEqual(['根目录', '相册']);
    expect(files.state.crumbs[1].folderId).toBe('dir-9');
    expect(files.state.items.map((i) => i.id)).toEqual(['c1']);
    expect(ui.state.activeSection).toBe('files');
    expect(dir.isDir).toBe(true);
  });

  it('打开搜索结果中的文件：定位到所在目录（parentFileId 优先），不触发下载', async () => {
    listDir.mockResolvedValue(listOk([fileItem('c42', '报告.docx')], 'p-b'));
    await files.openSearchResult(
      searchItem('c42', {
        name: '报告.docx',
        namePath: '/我的文档/2026/报告.docx',
        idPath: '/a/b/c42',
        parentFileId: 'p-b',
      }),
    );
    expect(listDir).toHaveBeenNthCalledWith(1, {
      path: '/我的文档/2026',
      folderId: 'p-b',
      domain: 'personal_new',
      cloudId: null,
    });
    expect(files.state.crumbs.map((c) => c.name)).toEqual(['根目录', '我的文档', '2026']);
    expect(files.state.crumbs[1].folderId).toBe('a');
    expect(files.state.crumbs[2].folderId).toBe('p-b');
    expect(files.state.items).toHaveLength(1);
    expect(getDownloadUrl).not.toHaveBeenCalled();
    expect(ui.state.activeSection).toBe('files');
  });

  it('文件缺少路径时：按 parentFileId 打开中性名称「所在目录」，不伪造目录名', async () => {
    listDir.mockResolvedValue(listOk([], 'd-77'));
    await files.openSearchResult(searchItem('f1', { name: 'a.txt', namePath: '', idPath: '', parentFileId: 'd-77' }));
    expect(listDir).toHaveBeenCalledWith(expect.objectContaining({ folderId: 'd-77', domain: 'personal_new' }));
    expect(listDir.mock.calls[0][0]).toEqual({
      path: null,
      folderId: 'd-77',
      domain: 'personal_new',
      cloudId: null,
    });
    expect(files.state.crumbs).toHaveLength(2);
    expect(files.state.crumbs[1]).toMatchObject({ name: '所在目录', folderId: 'd-77' });
  });

  it('文件直接位于根目录：回退根视图（不带 folderId），列表正常刷新', async () => {
    listDir.mockResolvedValue(listOk([fileItem('r1', 'root.txt')]));
    await files.openSearchResult(searchItem('r1', { name: 'root.txt', namePath: '/root.txt', idPath: '/r1', parentFileId: 'root' }));
    expect(files.state.crumbs).toHaveLength(1);
    expect(files.state.crumbs[0].name).toBe('根目录');
    expect(listDir).toHaveBeenCalledWith({ path: '/', folderId: null, domain: 'personal_new', cloudId: null });
    expect(files.state.items.map((i) => i.id)).toEqual(['r1']);
  });

  it('从其他存储域打开搜索结果：切回 personal_new 并清空树缓存/排序保留', async () => {
    files.state.domain = 'personal';
    files.state.cloudId = 'cloud-x';
    files.state.treeCache = { root: [dirItem('old', '旧')] };
    files.state.treeExpanded = ['root', 'old'];
    files.state.sortKey = 'time';
    files.state.sortDir = 'desc';
    files.state.searchQuery = '报告';
    listDir.mockResolvedValue(listOk([], 'p-b'));
    await files.openSearchResult(
      searchItem('c42', { name: '报告.docx', namePath: '/我的文档/报告.docx', idPath: '/a/c42', parentFileId: 'p-b' }),
    );
    expect(files.state.domain).toBe('personal_new');
    expect(files.state.cloudId).toBe('');
    expect(files.state.treeCache.old).toBeUndefined();
    expect(files.state.treeExpanded).toEqual(['root']);
    expect(files.state.sortKey).toBe('time');
    expect(files.state.sortDir).toBe('desc');
    expect(files.state.searchQuery).toBe('');
    expect(listDir.mock.calls[0][0]).toEqual({
      path: '/我的文档',
      folderId: 'p-b',
      domain: 'personal_new',
      cloudId: null,
    });
  });

  it('打开搜索结果后可用后退回到搜索前的目录（历史栈保留）', async () => {
    files.state.crumbs = [{ name: '根目录', path: '/', folderId: 'root-id' }, { name: '工作', path: '/工作', folderId: 'w1' }];
    files.state.history = [
      { domain: 'personal_new', cloudId: '', crumbs: [{ name: '根目录', path: '/', folderId: 'root-id' }] },
      { domain: 'personal_new', cloudId: '', crumbs: [{ name: '根目录', path: '/', folderId: 'root-id' }, { name: '工作', path: '/工作', folderId: 'w1' }] },
    ];
    files.state.historyIndex = 1;
    listDir.mockResolvedValue(listOk([], 'p-b'));
    await files.openSearchResult(
      searchItem('c42', { namePath: '/我的文档/报告.docx', idPath: '/a/c42', parentFileId: 'p-b' }),
    );
    expect(files.state.historyIndex).toBe(2);
    expect(files.state.history[1].crumbs[1].name).toBe('工作');
    listDir.mockClear();
    listDir.mockResolvedValue(listOk([fileItem('w-file', '周报.doc')], 'w1'));
    await files.goBack();
    expect(files.state.crumbs.map((c) => c.name)).toEqual(['根目录', '工作']);
    expect(listDir).toHaveBeenCalledWith(expect.objectContaining({ folderId: 'w1', domain: 'personal_new' }));
  });

  it('连续打开两条结果：较早的慢响应到达后被丢弃，列表保持后一次结果', async () => {
    let resolveFirst!: (v: ReturnType<typeof listOk>) => void;
    const first = new Promise<ReturnType<typeof listOk>>((resolve) => {
      resolveFirst = resolve;
    });
    listDir
      .mockImplementationOnce(() => first)
      .mockResolvedValueOnce(listOk([fileItem('second', '第二条.txt')], 'dir-b'));
    const p1 = files.openSearchResult(searchItem('a', { name: 'A', namePath: '/A', idPath: '/dir-a/a', parentFileId: 'dir-a' }));
    const p2 = files.openSearchResult(searchItem('b', { name: 'B', namePath: '/B', idPath: '/dir-b/b', parentFileId: 'dir-b' }));
    await p2;
    expect(files.state.items.map((i) => i.name)).toEqual(['第二条.txt']);
    resolveFirst(listOk([fileItem('stale', '迟到的旧目录.txt')], 'dir-a'));
    await p1;
    expect(files.state.items.map((i) => i.name)).toEqual(['第二条.txt']);
    expect(files.state.crumbs[files.state.crumbs.length - 1].folderId).toBe('dir-b');
  });

  it('搜索结果文件复制直链：按 personal_new 域取下载直链（覆盖当前所在域）', async () => {
    files.state.domain = 'personal';
    getDownloadUrl.mockResolvedValue('https://dl.example/direct');
    const fi: FileItem = { id: 'c42', name: '报告.docx', isDir: false, size: 10, created: '', updated: '', thumb: '', path: '/我的文档/报告.docx' };
    await files.showDirectLink(fi, 'personal_new');
    expect(getDownloadUrl).toHaveBeenCalledWith(fi, 'personal_new');
    expect(files.state.directLink.open).toBe(true);
    expect(files.state.directLink.url).toBe('https://dl.example/direct');
    expect(files.state.directLink.error).toBe('');
  });

  it('切换存储域时收起搜索面板并清本地目录过滤词', async () => {
    listDir.mockResolvedValue(listOk([]));
    search.setQuery('报告');
    expect(search.state.active).toBe(true);
    expect(search.state.query).toBe('报告');
    await files.setDomain('personal_new');
    expect(search.state.active).toBe(false);
    expect(search.state.query).toBe('');
    expect(search.state.keyword).toBe('');
    expect(files.state.searchQuery).toBe('');
  });

  it('面包屑返回/前进/打开分享时同样收起搜索面板', async () => {
    listDir.mockResolvedValue(listOk([]));
    files.state.crumbs = [{ name: '根目录', path: '/', folderId: 'r' }, { name: 'A', path: '/A', folderId: 'a' }];
    files.state.history = [
      { domain: 'personal_new', cloudId: '', crumbs: [{ name: '根目录', path: '/', folderId: 'r' }] },
      { domain: 'personal_new', cloudId: '', crumbs: [{ name: '根目录', path: '/', folderId: 'r' }, { name: 'A', path: '/A', folderId: 'a' }] },
    ];
    files.state.historyIndex = 1;
    search.setQuery('报告');
    await files.openBreadcrumb(0);
    expect(search.state.active).toBe(false);
    expect(files.state.searchQuery).toBe('');

    search.setQuery('报告');
    await files.goBack();
    expect(search.state.active).toBe(false);

    search.setQuery('报告');
    await files.openShare('https://yun.139.com/shareweb/#/w/i/abc123');
    expect(search.state.active).toBe(false);
    expect(search.state.query).toBe('');
  });
});
