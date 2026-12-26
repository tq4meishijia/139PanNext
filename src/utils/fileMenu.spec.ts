import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { FileItem } from '../types/api';
import { buildItemMenu, runItemAction } from './fileMenu';
import { useFilesStore } from '../stores/files';
import { usePreviewStore } from '../stores/preview';
import { useUiStore } from '../stores/ui';

vi.mock('../api/client', () => ({
  invokeCmd: vi.fn(),
  listenSafe: vi.fn(async () => () => undefined),
  pickDirectory: vi.fn(),
  pickUploadFiles: vi.fn(async () => []),
  pickUploadFolders: vi.fn(async () => []),
  copyText: vi.fn(),
  openExternal: vi.fn(async () => undefined),
}));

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

function file(over: Partial<FileItem> = {}): FileItem {
  return { id: 'f-1', name: 'notes.txt', size: 10, isDir: false, created: '', updated: '', thumb: '', ...over };
}

describe('file menu preview integration', () => {
  const files = useFilesStore();
  const ui = useUiStore();
  const preview = usePreviewStore();

  beforeEach(() => {
    preview.close();
    ui.state.activeSection = 'files';
    files.state.domain = 'personal_new';
  });

  it('offers 预览 as the bold primary item for a file, and 打开 for a folder', () => {
    const fileItems = buildItemMenu(file());
    const primary = fileItems[0];
    expect(primary.id).toBe('preview');
    expect(primary.label).toBe('预览');
    expect(primary.bold).toBe(true);
    expect(fileItems.some((i) => i.id === 'open')).toBe(false);
    // 既有条目保留
    expect(fileItems.map((i) => i.id)).toEqual(expect.arrayContaining(['download', 'direct-link', 'rename', 'move', 'copy', 'delete']));

    const dirItems = buildItemMenu(file({ id: 'd-1', name: 'docs', isDir: true }));
    expect(dirItems[0].id).toBe('open');
    expect(dirItems[0].label).toBe('打开');
    expect(dirItems.some((i) => i.id === 'preview')).toBe(false);
  });

  it('selecting 预览 opens the viewer for the file with the current domain and does not download', async () => {
    const item = file();
    const menu = buildItemMenu(item);
    menu[0].onSelect?.();
    expect(preview.state.open).toBe(true);
    expect(preview.state.item?.id).toBe(item.id);
    expect(preview.state.domain).toBe('personal_new');
    expect(files.state.downloadConfirmOpen).toBe(false);
  });

  it('runItemAction("preview") is a no-op for folders; runItemAction("open") previews files', () => {
    runItemAction('preview', file({ id: 'd-1', isDir: true }));
    expect(preview.state.open).toBe(false);

    runItemAction('open', file({ id: 'f-2', name: 'a.png' }));
    expect(preview.state.open).toBe(true);
    expect(preview.state.item?.id).toBe('f-2');
  });

  it('uses the share domain when the list is a share view', () => {
    ui.state.activeSection = 'shares';
    runItemAction('preview', file({ id: 'share-1' }));
    expect(preview.state.open).toBe(true);
    expect(preview.state.domain).toBe('share');
  });

  it('multiple selection removes the single-item preview entry', () => {
    const a = file({ id: 'a' });
    const b = file({ id: 'b' });
    files.state.selectedIds = [a.id, b.id];
    files.state.items = [a, b];
    const menu = buildItemMenu(a);
    expect(menu.some((i) => i.id === 'preview')).toBe(false);
    expect(menu.some((i) => i.id === 'open')).toBe(false);
  });
});

describe('files.openItem routes files to preview', () => {
  const files = useFilesStore();
  const ui = useUiStore();
  const preview = usePreviewStore();

  beforeEach(() => {
    preview.close();
    ui.state.activeSection = 'files';
    files.state.domain = 'personal_new';
  });

  it('double-clicking a file opens the preview instead of downloading', async () => {
    await files.openItem(file({ id: 'f-9', name: 'manual.pdf' }));
    expect(preview.state.open).toBe(true);
    expect(preview.state.item?.name).toBe('manual.pdf');
    expect(preview.state.domain).toBe('personal_new');
    expect(files.state.downloadConfirmOpen).toBe(false);
    expect(files.state.downloadConfirmItems).toEqual([]);
  });

  it('in share view a file opens the preview with domain "share"', async () => {
    ui.state.activeSection = 'shares';
    await files.openItem(file({ id: 'share-9', name: 'movie.mp4' }));
    expect(preview.state.open).toBe(true);
    expect(preview.state.domain).toBe('share');
  });
});
