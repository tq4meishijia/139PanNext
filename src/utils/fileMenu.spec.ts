import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { AppStatus, FileItem } from '../types/api';

/**
 * F13 右键菜单 / 批量动作集成测试（不挂载组件）：
 * 验证菜单里的「加入本机收藏 / 本机标签…」项、批量语义、分享视图拒绝，以及成功后 UI 状态。
 */

const api = vi.hoisted(() => ({
  get: vi.fn(),
  setStar: vi.fn(),
  createTag: vi.fn(),
  renameTag: vi.fn(),
  deleteTag: vi.fn(),
  setFileTags: vi.fn(),
}));

vi.mock('../api/client', () => ({
  invokeCmd: vi.fn(),
  listenSafe: vi.fn(async () => () => undefined),
  pickDirectory: vi.fn(),
  pickUploadFiles: vi.fn(async () => []),
  pickUploadFolders: vi.fn(async () => []),
  copyText: vi.fn(),
  openExternal: vi.fn(),
}));

vi.mock('../api/favorites', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/favorites')>();
  return { ...actual, favoritesApi: api };
});

vi.mock('../api/cloud', () => ({
  cloudApi: {
    listDir: vi.fn(async () => ({ path: '/', folderId: '', items: [] })),
    createFolder: vi.fn(),
    renameItem: vi.fn(),
    moveItems: vi.fn(),
    removeItems: vi.fn(),
    getDownloadUrl: vi.fn(),
    getDownloadUrlByPath: vi.fn(),
    shareList: vi.fn(),
    shareDownloadUrl: vi.fn(),
    openLocalPath: vi.fn(),
  },
}));

vi.mock('../api/downloads', () => ({ downloadsApi: {} }));
vi.mock('../api/transfers', () => ({ transfersApi: {} }));
vi.mock('../api/preview', () => ({ previewApi: { get: vi.fn(() => new Promise(() => undefined)) } }));

import { emptyFavoritesBucket, type FavoritesBucket } from '../api/favorites';
import { usePreviewStore } from '../stores/preview';
import { buildItemMenu, runItemAction } from './fileMenu';
import { useFilesStore } from '../stores/files';
import { useUiStore } from '../stores/ui';
import { useAuthStore } from '../stores/auth';
import { useFavoritesStore } from '../stores/favorites';

const files = useFilesStore();
const ui = useUiStore();
const auth = useAuthStore();
const fav = useFavoritesStore();

function file(id: string, isDir = false, extra: Partial<FileItem> = {}): FileItem {
  return { id, name: `${id}${isDir ? '' : '.txt'}`, isDir, size: isDir ? 0 : 10, created: '', updated: '', thumb: '', ...extra };
}

function status(): AppStatus {
  return {
    loggedIn: true,
    accountMasked: '138****8000',
    account: '13800008000',
    type: 'personal_new',
    clientType: 'web',
    cloudId: '',
    hasMailCookies: false,
    personalHost: '',
    authExpiresAtMs: null,
    quota: null,
  };
}

function echo(mutate: (b: FavoritesBucket) => void): FavoritesBucket {
  const cur = JSON.parse(JSON.stringify(fav.state.bucket)) as FavoritesBucket;
  mutate(cur);
  return cur;
}

beforeEach(() => {
  vi.clearAllMocks();
  auth.state.status = status();
  ui.state.activeSection = 'files';
  ui.state.toasts = [];
  files.state.domain = 'personal_new';
  files.state.items = [file('f1'), file('f2'), file('dir1', true)];
  files.state.selectedIds = [];
  files.state.anchorId = '';
  fav.resetFavorites();
  fav.state.scope = { domain: 'personal_new', cloudId: '' };
  fav.state.loaded = true;
  fav.state.bucket = emptyFavoritesBucket();
  api.setStar.mockImplementation((_s, req) =>
    Promise.resolve(
      echo((b) => {
        if (req.starred) b.favorites[req.fileId] = { fileId: req.fileId, name: req.name, isDir: req.isDir, dirPath: req.dirPath || '', favoritedAt: 1 };
        else delete b.favorites[req.fileId];
      }),
    ),
  );
});

describe('buildItemMenu：本机收藏 / 本机标签菜单项', () => {
  it('单选文件：包含「加入本机收藏」「本机标签…」，且明确标注仅本机、不跨设备同步', () => {
    const items = buildItemMenu(files.state.items[0]);
    const favItem = items.find((i) => i.id === 'toggle-favorite');
    const tagItem = items.find((i) => i.id === 'edit-tags');
    expect(favItem).toBeTruthy();
    expect(favItem?.label).toBe('加入本机收藏');
    expect(favItem?.disabled).toBeFalsy();
    expect(favItem?.title).toContain('不跨设备同步');
    expect(favItem?.title).toContain('不写回云盘');
    expect(tagItem?.label).toBe('本机标签…');
    expect(tagItem?.title).toContain('仅保存在此设备');
    // 合并 F11 后文件首项为「预览」；合并 F06 后在标签与重命名之间增加「分享」
    expect(items.map((i) => i.id)).toEqual([
      'preview',
      'download',
      'direct-link',
      'toggle-favorite',
      'edit-tags',
      'share',
      'rename',
      'move',
      'copy',
      'delete',
    ]);
    // 第一次右键会把该项设为唯一选中项
    expect(files.state.selectedIds).toEqual(['f1']);
  });

  it('已收藏的文件：菜单文案变为「取消本机收藏」', () => {
    fav.state.bucket = { ...emptyFavoritesBucket(), favorites: { f1: { fileId: 'f1', name: 'f1.txt', isDir: false, dirPath: '', favoritedAt: 1 } } };
    const items = buildItemMenu(files.state.items[0]);
    expect(items.find((i) => i.id === 'toggle-favorite')?.label).toBe('取消本机收藏');
  });

  it('多选：部分已收藏 → 批量「加入本机收藏（N 项）」；全部已收藏 → 「取消本机收藏（N 项）」', () => {
    files.state.selectedIds = ['f1', 'f2'];
    files.state.items[0] = file('f1');
    fav.state.bucket = { ...emptyFavoritesBucket(), favorites: { f1: { fileId: 'f1', name: 'f1.txt', isDir: false, dirPath: '', favoritedAt: 1 } } };
    let items = buildItemMenu(files.state.items[0]);
    expect(items.find((i) => i.id === 'toggle-favorite')?.label).toBe('加入本机收藏（2 项）');
    expect(items.find((i) => i.id === 'edit-tags')?.label).toBe('本机标签…（已选 2 项）');
    expect(items[0]).toMatchObject({ id: 'header-sel', label: '已选 2 项', header: true });

    fav.state.bucket = {
      ...emptyFavoritesBucket(),
      favorites: {
        f1: { fileId: 'f1', name: 'f1.txt', isDir: false, dirPath: '', favoritedAt: 1 },
        f2: { fileId: 'f2', name: 'f2.txt', isDir: false, dirPath: '', favoritedAt: 1 },
      },
    };
    items = buildItemMenu(files.state.items[0]);
    expect(items.find((i) => i.id === 'toggle-favorite')?.label).toBe('取消本机收藏（2 项）');
  });

  it('分享浏览视图：本机收藏/标签项禁用（不可点击）并说明原因', () => {
    ui.state.activeSection = 'shares';
    const items = buildItemMenu(files.state.items[0]);
    const favItem = items.find((i) => i.id === 'toggle-favorite');
    const tagItem = items.find((i) => i.id === 'edit-tags');
    expect(favItem?.disabled).toBe(true);
    expect(tagItem?.disabled).toBe(true);
    expect(favItem?.title).toContain('分享浏览视图不支持');
  });
});

describe('runItemAction：收藏切换 / 打开标签对话框 / 分享视图拒绝', () => {
  it('toggle-favorite：收藏当前项（批量语义：全部已收藏才取消）', async () => {
    files.state.selectedIds = ['f1', 'f2'];
    runItemAction('toggle-favorite', files.state.items[0]);
    await vi.waitFor(() => expect(fav.isFavorite('f2')).toBe(true));
    expect(fav.isFavorite('f1')).toBe(true);
    expect(api.setStar).toHaveBeenCalledTimes(2);

    api.setStar.mockClear();
    runItemAction('toggle-favorite', files.state.items[0]);
    await vi.waitFor(() => expect(fav.isFavorite('f1')).toBe(false));
    expect(fav.isFavorite('f2')).toBe(false);
    expect(api.setStar).toHaveBeenCalledTimes(2);
    expect(ui.state.toasts.filter((t) => t.type === 'error')).toEqual([]);
  });

  it('toggle-favorite 失败：回滚并弹出错误 toast', async () => {
    api.setStar.mockRejectedValue(new Error('ERR_FAVORITES_IO:磁盘只读'));
    runItemAction('toggle-favorite', files.state.items[0]);
    await vi.waitFor(() => expect(ui.state.toasts.some((t) => t.type === 'error')).toBe(true));
    expect(fav.isFavorite('f1')).toBe(false);
    expect(ui.state.toasts.some((t) => t.type === 'error' && t.message.includes('磁盘只读'))).toBe(true);
  });

  it('edit-tags：打开本机标签对话框，目标为当前选择池', () => {
    files.state.selectedIds = ['f1', 'f2'];
    runItemAction('edit-tags', files.state.items[0]);
    expect(fav.state.tagDialogOpen).toBe(true);
    expect(fav.state.tagTargets.map((t) => t.id)).toEqual(['f1', 'f2']);
  });

  it('分享视图：toggle-favorite / edit-tags 均被拒绝（info toast、不发请求、不打开对话框）', () => {
    ui.state.activeSection = 'shares';
    runItemAction('toggle-favorite', files.state.items[0]);
    runItemAction('edit-tags', files.state.items[0]);
    expect(api.setStar).not.toHaveBeenCalled();
    expect(fav.state.tagDialogOpen).toBe(false);
    expect(fav.isFavorite('f1')).toBe(false);
    const infos = ui.state.toasts.filter((t) => t.type === 'info' && t.message.includes('分享浏览视图不支持本机收藏与标签'));
    expect(infos.length).toBeGreaterThanOrEqual(1);
  });

  it('文件夹同样可收藏（isDir=true 传给后端）', async () => {
    runItemAction('toggle-favorite', files.state.items[2]);
    await vi.waitFor(() => expect(fav.isFavorite('dir1')).toBe(true));
    expect(api.setStar.mock.calls[0][1]).toMatchObject({ fileId: 'dir1', name: 'dir1', isDir: true, starred: true });
  });
});

// ── F11 预览菜单 + 双击打开预览（合并后回归；本地 pfile 适配 F13 的 file() 签名）──
function pfile(over: Partial<FileItem> = {}): FileItem {
  return file('f-1', false, over);
}

describe('file menu preview integration (F11 + F13 merged)', () => {
  const preview = usePreviewStore();

  beforeEach(() => {
    preview.close();
    ui.state.activeSection = 'files';
    files.state.domain = 'personal_new';
  });

  it('offers 预览 as the bold primary item for a file, and 打开 for a folder', () => {
    const fileItems = buildItemMenu(pfile());
    const primary = fileItems[0];
    expect(primary.id).toBe('preview');
    expect(primary.label).toBe('预览');
    expect(primary.bold).toBe(true);
    expect(fileItems.some((i) => i.id === 'open')).toBe(false);
    expect(fileItems.map((i) => i.id)).toEqual(expect.arrayContaining(['download', 'direct-link', 'rename', 'move', 'copy', 'delete']));

    const dirItems = buildItemMenu(pfile({ id: 'd-1', name: 'docs', isDir: true }));
    expect(dirItems[0].id).toBe('open');
    expect(dirItems[0].label).toBe('打开');
    expect(dirItems.some((i) => i.id === 'preview')).toBe(false);
  });

  it('selecting 预览 opens the viewer for the file with the current domain and does not download', () => {
    const item = pfile();
    const menu = buildItemMenu(item);
    menu[0].onSelect?.();
    expect(preview.state.open).toBe(true);
    expect(preview.state.item?.id).toBe(item.id);
    expect(preview.state.domain).toBe('personal_new');
    expect(files.state.downloadConfirmOpen).toBe(false);
  });

  it('runItemAction("preview") is a no-op for folders; runItemAction("open") previews files', () => {
    runItemAction('preview', pfile({ id: 'd-1', isDir: true }));
    expect(preview.state.open).toBe(false);

    runItemAction('open', pfile({ id: 'f-2', name: 'a.png' }));
    expect(preview.state.open).toBe(true);
    expect(preview.state.item?.id).toBe('f-2');
  });

  it('uses the share domain when the list is a share view', () => {
    ui.state.activeSection = 'shares';
    runItemAction('preview', pfile({ id: 'share-1' }));
    expect(preview.state.open).toBe(true);
    expect(preview.state.domain).toBe('share');
  });

  it('multiple selection removes the single-item preview entry', () => {
    const a = pfile({ id: 'a' });
    const b = pfile({ id: 'b' });
    files.state.selectedIds = [a.id, b.id];
    files.state.items = [a, b];
    const menu = buildItemMenu(a);
    expect(menu.some((i) => i.id === 'preview')).toBe(false);
    expect(menu.some((i) => i.id === 'open')).toBe(false);
  });

  it('double-clicking a file opens the preview instead of downloading', async () => {
    await files.openItem(pfile({ id: 'f-9', name: 'manual.pdf' }));
    expect(preview.state.open).toBe(true);
    expect(preview.state.item?.name).toBe('manual.pdf');
    expect(preview.state.domain).toBe('personal_new');
    expect(files.state.downloadConfirmOpen).toBe(false);
    expect(files.state.downloadConfirmItems).toEqual([]);
  });

  it('in share view a file opens the preview with domain "share"', async () => {
    ui.state.activeSection = 'shares';
    await files.openItem(pfile({ id: 'share-9', name: 'movie.mp4' }));
    expect(preview.state.open).toBe(true);
    expect(preview.state.domain).toBe('share');
  });
});
