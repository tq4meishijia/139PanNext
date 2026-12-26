import { describe, expect, it } from 'vitest';
import { resetAccountViews } from './accountScoped';
import { useFilesStore } from '../stores/files';
import { useSearchStore } from '../stores/search';
import { usePreviewStore } from '../stores/preview';
import { useRecycleStore } from '../stores/recycle';
import { useFavoritesStore } from '../stores/favorites';
import { useUiStore } from '../stores/ui';

describe('F07 resetAccountViews：切换/退出账号时丢弃上一个账号的视图缓存', () => {
  it('清空文件列表、面包屑、树缓存、搜索、预览、回收站、收藏筛选与右键菜单', () => {
    const files = useFilesStore();
    const search = useSearchStore();
    const preview = usePreviewStore();
    const recycle = useRecycleStore();
    const favorites = useFavoritesStore();
    const ui = useUiStore();

    // 模拟 A 账号加载后的内存状态
    files.state.items = [{ id: 'a-1', name: 'A的私密文件', isDir: false } as never];
    files.state.hasLoaded = true;
    files.state.domain = 'family';
    files.state.history = [{ domain: 'family', cloudId: 'cid-a', name: '家庭云' } as never];
    files.state.treeCache = { 'family:cid-a:root': [] as never };
    files.state.searchQuery = 'A的私密文件';
    files.state.quota = { total: 1, used: 1, free: 0 };

    search.state.active = true;
    search.state.query = 'A的私密文件';
    search.state.keyword = 'A的私密文件';

    preview.state.open = true;

    recycle.state.items = [{ id: 'r-1', name: 'A回收站文件' } as never];
    recycle.state.hasLoaded = true;

    favorites.state.filter.starredOnly = true;
    favorites.state.filter.tagIds = ['tag-a'];
    favorites.state.bucket = { level: 0, files: { 'a-1': { starred: true, tagIds: ['tag-a'] } }, tags: [] } as never;
    favorites.state.loaded = true;

    ui.state.contextMenu.visible = true;

    resetAccountViews();

    expect(files.state.items).toEqual([]);
    expect(files.state.hasLoaded).toBe(false);
    expect(files.state.domain).toBe('personal_new');
    expect(files.state.history).toEqual([]);
    expect(files.state.treeCache).toEqual({});
    expect(files.state.treeExpanded).toEqual(['root']);
    expect(files.state.searchQuery).toBe('');
    expect(files.state.quota).toBeNull();
    expect(files.state.share.linkId).toBe('');

    expect(search.state.active).toBe(false);
    expect(search.state.query).toBe('');
    expect(search.state.keyword).toBe('');

    expect(preview.state.open).toBe(false);

    expect(recycle.state.items).toEqual([]);
    expect(recycle.state.hasLoaded).toBe(false);

    expect(favorites.state.filter.starredOnly).toBe(false);
    expect(favorites.state.filter.tagIds).toEqual([]);
    expect(favorites.state.loaded).toBe(false);

    expect(ui.state.contextMenu.visible).toBe(false);
  });
});
