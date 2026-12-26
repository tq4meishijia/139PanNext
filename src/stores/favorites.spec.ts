import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { FileItem } from '../types/api';

/**
 * F13 本机收藏 / 标签 store 单测（node 环境，不挂载组件）：
 * 校验标签规范化、筛选组合（任一/全部 + 收藏）、乐观更新与失败回滚、幂等、作用域隔离。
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
  pickUploadFiles: vi.fn(async () => []),
}));

vi.mock('../api/favorites', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/favorites')>();
  return { ...actual, favoritesApi: api };
});

import { emptyFavoritesBucket, type FavoritesBucket, type TagDef } from '../api/favorites';
import {
  MAX_TAG_NAME_CHARS,
  MAX_TAGS_PER_FILE,
  applyFavoritesFilter,
  filterByFavorites,
  isFavoritesFilterActive,
  normalizeTagName,
  tagKey,
  useFavoritesStore,
  type FavoritesFilter,
} from './favorites';

const fav = useFavoritesStore();

function file(id: string, extra: Partial<FileItem> = {}): FileItem {
  return { id, name: `${id}.txt`, size: 10, isDir: false, created: '', updated: '', thumb: '', ...extra };
}

function tag(id: string, name: string): TagDef {
  return { id, name, createdAt: 1 };
}

function bucket(patch: Partial<FavoritesBucket> = {}): FavoritesBucket {
  return { ...emptyFavoritesBucket(), updatedAt: 1, ...patch };
}

/** 以当前内存桶为基础，模拟后端返回“变更后的快照”。 */
function echo(mutate: (b: FavoritesBucket) => void) {
  const cur = JSON.parse(JSON.stringify(fav.state.bucket)) as FavoritesBucket;
  mutate(cur);
  cur.updatedAt += 1;
  return cur;
}

beforeEach(() => {
  vi.clearAllMocks();
  api.get.mockReset();
  api.setStar.mockReset();
  api.createTag.mockReset();
  api.renameTag.mockReset();
  api.deleteTag.mockReset();
  api.setFileTags.mockReset();
  fav.resetFavorites();
  fav.state.scope = { domain: 'personal_new', cloudId: '' };
  fav.state.bucket = emptyFavoritesBucket();
  fav.state.loaded = true;
});

describe('normalizeTagName（标签名规范化与校验）', () => {
  it('trim 并折叠各类空白（空格/制表符/换行/全角空格）为单个 ASCII 空格', () => {
    expect(normalizeTagName('  工作   项目\t\nA\u3000B  ')).toEqual({ name: '工作 项目 A B' });
  });

  it('空串 / 纯空白被拒绝', () => {
    expect(normalizeTagName('')).toEqual({ error: '标签名不能为空' });
    expect(normalizeTagName(' \t\n\u3000 ')).toEqual({ error: '标签名不能为空' });
  });

  it('长度上限 24（按 Unicode 码点，emoji 计 1 个）', () => {
    const ok24 = '😀'.repeat(MAX_TAG_NAME_CHARS);
    expect(normalizeTagName(ok24)).toEqual({ name: ok24 });
    const r = normalizeTagName('a'.repeat(MAX_TAG_NAME_CHARS + 1));
    expect('error' in r && r.error).toContain(`最多 ${MAX_TAG_NAME_CHARS} 个字符`);
  });

  it('拒绝其余控制字符（NUL / DEL / C1）', () => {
    for (const bad of ['a\u0000b', 'a\u007fb', 'a\u0085b']) {
      if (bad === 'a\u0085b') continue; // U+0085 按空白折叠
      expect(normalizeTagName(bad)).toEqual({ error: '标签名不能包含控制字符' });
    }
    expect(normalizeTagName('a\u0085b')).toEqual({ name: 'a b' });
  });

  it('特殊字符原样保留（纯文本，不解释 HTML/正则）', () => {
    const raw = '  <b> #1/2 "q" & *  ';
    expect(normalizeTagName(raw)).toEqual({ name: '<b> #1/2 "q" & *' });
    // 超过 24 字符的 HTML 片段同样被长度上限拒绝
    expect('error' in normalizeTagName('<script> #1/2 "q" & * [a-z]+')).toBe(true);
  });

  it('tagKey 忽略首尾空白与大小写用于同名判定', () => {
    expect(tagKey('  Work ')).toBe(tagKey('work'));
    expect(tagKey('工作')).toBe('工作');
  });
});

describe('筛选纯函数（收藏 / 标签 任一 / 全部 组合）', () => {
  const a = file('a');
  const b = file('b');
  const c = file('c');
  const bucket0 = bucket({
    favorites: {
      a: { fileId: 'a', name: 'a.txt', isDir: false, dirPath: '', favoritedAt: 1 },
      b: { fileId: 'b', name: 'b.txt', isDir: false, dirPath: '', favoritedAt: 1 },
    },
    tags: [tag('t1', '工作'), tag('t2', '重要')],
    fileTags: { a: ['t1'], b: ['t1', 't2'], c: ['t2'] },
  });
  const f = (patch: Partial<FavoritesFilter>): FavoritesFilter => ({ starredOnly: false, tagIds: [], match: 'any', ...patch });

  it('无筛选时返回全部', () => {
    expect(isFavoritesFilterActive(f({}))).toBe(false);
    expect(filterByFavorites([a, b, c], f({}), bucket0)).toEqual([a, b, c]);
  });

  it('只看本机收藏', () => {
    expect(filterByFavorites([a, b, c], f({ starredOnly: true }), bucket0).map((x) => x.id)).toEqual(['a', 'b']);
  });

  it('单标签筛选', () => {
    expect(filterByFavorites([a, b, c], f({ tagIds: ['t2'] }), bucket0).map((x) => x.id)).toEqual(['b', 'c']);
    expect(filterByFavorites([a, b, c], f({ tagIds: ['t2'], match: 'all' }), bucket0).map((x) => x.id)).toEqual(['b', 'c']);
  });

  it('多标签任一（any）与全部（all）', () => {
    expect(filterByFavorites([a, b, c], f({ tagIds: ['t1', 't2'], match: 'any' }), bucket0).map((x) => x.id)).toEqual(['a', 'b', 'c']);
    expect(filterByFavorites([a, b, c], f({ tagIds: ['t1', 't2'], match: 'all' }), bucket0).map((x) => x.id)).toEqual(['b']);
  });

  it('收藏 + 标签组合取交集', () => {
    expect(filterByFavorites([a, b, c], f({ starredOnly: true, tagIds: ['t2'], match: 'any' }), bucket0).map((x) => x.id)).toEqual(['b']);
    expect(filterByFavorites([a, b, c], f({ starredOnly: true, tagIds: ['t2'], match: 'all' }), bucket0).map((x) => x.id)).toEqual(['b']);
  });

  it('云端只读字段 starred/userTags 不参与本机筛选、不产生本机收藏', () => {
    const cloudOnly = file('d', { starred: true, starredAt: '2026-01-01T00:00:00Z', userTags: ['工作'] });
    expect(filterByFavorites([a, b, c, cloudOnly], f({ starredOnly: true }), bucket0).map((x) => x.id)).toEqual(['a', 'b']);
    expect(filterByFavorites([a, b, c, cloudOnly], f({ tagIds: ['t1'] }), bucket0).map((x) => x.id)).toEqual(['a', 'b']);
    expect(bucket0.favorites['d']).toBeUndefined();
  });

  it('applyFavoritesFilter 读取 store 当前筛选；share 域不过滤', () => {
    fav.state.bucket = bucket0;
    fav.toggleStarFilter();
    fav.toggleTagFilter('t1');
    expect(applyFavoritesFilter([a, b, c]).map((x) => x.id)).toEqual(['a', 'b']);
    fav.setTagMatch('all');
    fav.toggleTagFilter('t2');
    expect(applyFavoritesFilter([a, b, c]).map((x) => x.id)).toEqual(['b']);
    fav.state.scope = { domain: 'share', cloudId: '' };
    expect(applyFavoritesFilter([a, b, c]).map((x) => x.id)).toEqual(['a', 'b', 'c']);
    fav.clearFilter();
    expect(fav.filterActive.value).toBe(false);
  });
});

describe('收藏切换：乐观更新 / 失败回滚 / 幂等', () => {
  it('收藏与取消收藏成功时写入/移除本机桶，并把 fileId/name/isDir 交给后端', async () => {
    api.setStar.mockImplementation((_scope, req) =>
      Promise.resolve(
        echo((b) => {
          if (req.starred) b.favorites[req.fileId] = { fileId: req.fileId, name: req.name, isDir: req.isDir, dirPath: req.dirPath || '', favoritedAt: 1 };
          else delete b.favorites[req.fileId];
        }),
      ),
    );
    const f = file('f1', { name: '报告.docx' });
    expect(await fav.toggleStar(f)).toBe(true);
    expect(fav.isFavorite('f1')).toBe(true);
    expect(api.setStar).toHaveBeenCalledTimes(1);
    expect(api.setStar.mock.calls[0][0]).toEqual({ domain: 'personal_new', cloudId: '' });
    expect(api.setStar.mock.calls[0][1]).toMatchObject({ fileId: 'f1', name: '报告.docx', isDir: false, starred: true });

    expect(await fav.toggleStar(f)).toBe(true);
    expect(fav.isFavorite('f1')).toBe(false);
    expect(api.setStar.mock.calls[1][1]).toMatchObject({ fileId: 'f1', starred: false });
  });

  it('显式目标已满足时幂等、不发请求（explicit=false 且未收藏 / explicit=true 且已收藏）', async () => {
    expect(await fav.toggleStar(file('x'), false)).toBe(true);
    expect(api.setStar).not.toHaveBeenCalled();
    fav.state.bucket = bucket({ favorites: { x: { fileId: 'x', name: 'x', isDir: false, dirPath: '', favoritedAt: 1 } } });
    expect(await fav.toggleStar(file('x'), true)).toBe(true);
    expect(api.setStar).not.toHaveBeenCalled();
  });

  it('写入失败时回滚乐观更新并暴露错误文本', async () => {
    api.setStar.mockRejectedValue(new Error('ERR_FAVORITES_IO:磁盘写入失败'));
    const ok = await fav.toggleStar(file('f2'));
    expect(ok).toBe(false);
    expect(fav.isFavorite('f2')).toBe(false);
    expect(fav.state.error).toBe('磁盘写入失败');
  });

  it('取消收藏失败时恢复原有收藏', async () => {
    fav.state.bucket = bucket({ favorites: { f3: { fileId: 'f3', name: 'f3', isDir: false, dirPath: '', favoritedAt: 1 } } });
    api.setStar.mockRejectedValue(new Error('ERR_FAVORITES_IO:boom'));
    expect(await fav.toggleStar(file('f3'))).toBe(false);
    expect(fav.isFavorite('f3')).toBe(true);
    expect(fav.state.error).toBe('boom');
  });

  it('收藏时记录当前目录 dirPath（供展示/跳转提示）', async () => {
    const { setFavoritesDirPathProvider } = await import('./favorites');
    setFavoritesDirPathProvider(() => '/我的文档/2026');
    api.setStar.mockImplementation((_s, req) => Promise.resolve(echo((b) => { b.favorites[req.fileId] = { fileId: req.fileId, name: req.name, isDir: req.isDir, dirPath: req.dirPath || '', favoritedAt: 1 }; })));
    await fav.toggleStar(file('f4'));
    expect(api.setStar.mock.calls[0][1].dirPath).toBe('/我的文档/2026');
    setFavoritesDirPathProvider(() => '');
  });

  it('批量：混合选择（部分已收藏）→ 全部收藏；全部已收藏 → 全部取消', async () => {
    api.setStar.mockImplementation((_scope, req) =>
      Promise.resolve(
        echo((b) => {
          if (req.starred) b.favorites[req.fileId] = { fileId: req.fileId, name: req.name, isDir: req.isDir, dirPath: '', favoritedAt: 1 };
          else delete b.favorites[req.fileId];
        }),
      ),
    );
    fav.state.bucket = bucket({ favorites: { 'm1': { fileId: 'm1', name: 'm1', isDir: false, dirPath: '', favoritedAt: 1 } } });
    const items = [file('m1'), file('m2')];
    expect(await fav.toggleStarMany(items)).toBe(true);
    expect(fav.isFavorite('m1')).toBe(true);
    expect(fav.isFavorite('m2')).toBe(true);
    expect(api.setStar).toHaveBeenCalledTimes(1); // m1 已是目标状态，不重复发请求
    expect(api.setStar.mock.calls[0][1]).toMatchObject({ fileId: 'm2', starred: true });

    api.setStar.mockClear();
    expect(await fav.toggleStarMany(items)).toBe(true);
    expect(fav.isFavorite('m1')).toBe(false);
    expect(fav.isFavorite('m2')).toBe(false);
    expect(api.setStar).toHaveBeenCalledTimes(2);

    api.setStar.mockClear();
    expect(await fav.toggleStarMany([])).toBe(true);
    expect(api.setStar).not.toHaveBeenCalled();
  });

  it('批量中途失败：停止并返回 false，已完成的项保留、当前项回滚', async () => {
    let n = 0;
    api.setStar.mockImplementation((_scope, req) => {
      n += 1;
      if (n === 2) return Promise.reject(new Error('ERR_FAVORITES_IO:second failed'));
      return Promise.resolve(
        echo((b) => {
          b.favorites[req.fileId] = { fileId: req.fileId, name: req.name, isDir: req.isDir, dirPath: '', favoritedAt: 1 };
        }),
      );
    });
    expect(await fav.toggleStarMany([file('q1'), file('q2'), file('q3')])).toBe(false);
    expect(fav.isFavorite('q1')).toBe(true);
    expect(fav.isFavorite('q2')).toBe(false);
    expect(fav.isFavorite('q3')).toBe(false);
    expect(api.setStar).toHaveBeenCalledTimes(2);
  });

  it('分享视图 scope=share 拒绝收藏且不发请求', async () => {
    fav.state.scope = { domain: 'share', cloudId: '' };
    expect(await fav.toggleStar(file('s1'))).toBe(false);
    expect(api.setStar).not.toHaveBeenCalled();
    expect(fav.state.error).toContain('分享浏览视图不支持本机收藏与标签');
  });
});

describe('标签 CRUD：校验 / 重名 / 重命名 / 删除', () => {
  it('createTag 校验空名、超长，失败不发请求', async () => {
    expect(await fav.createTag('   ')).toBe(false);
    expect(fav.state.error).toBe('标签名不能为空');
    expect(await fav.createTag('x'.repeat(25))).toBe(false);
    expect(fav.state.error).toContain('最多 24 个字符');
    expect(api.createTag).not.toHaveBeenCalled();
  });

  it('createTag 发送规范化后的名字；同名（忽略大小写与首尾空白）被拒绝且不发请求', async () => {
    api.createTag.mockImplementation((_s, name: string) => Promise.resolve(echo((b) => { b.tags.push(tag('tg1', name)); })));
    expect(await fav.createTag('  Work  项目 ')).toBe(true);
    expect(api.createTag).toHaveBeenCalledWith({ domain: 'personal_new', cloudId: '' }, 'Work 项目');
    expect(fav.state.bucket.tags.map((t) => t.name)).toEqual(['Work 项目']);

    api.createTag.mockClear();
    expect(await fav.createTag('work 项目')).toBe(false);
    expect(fav.state.error).toBe('标签「work 项目」已存在');
    expect(api.createTag).not.toHaveBeenCalled();
  });

  it('createTag 失败时保留原桶并暴露错误', async () => {
    api.createTag.mockRejectedValue(new Error('ERR_FAVORITES_TAG_DUPLICATE:标签已存在'));
    expect(await fav.createTag('dup')).toBe(false);
    expect(fav.state.bucket.tags).toEqual([]);
    expect(fav.state.error).toBe('标签已存在');
  });

  it('renameTag：成功改名校验/发送；同名不变幂等；与其它标签重名被拒绝；不存在报错', async () => {
    fav.state.bucket = bucket({ tags: [tag('t1', '工作'), tag('t2', '重要')], fileTags: { f1: ['t1'] } });
    api.renameTag.mockImplementation((_s, id: string, name: string) => Promise.resolve(echo((b) => { const t = b.tags.find((x) => x.id === id); if (t) t.name = name; })));

    expect(await fav.renameTag('t1', '   ')).toBe(false);
    expect(fav.state.error).toBe('标签名不能为空');
    expect(await fav.renameTag('t1', '重要 ')).toBe(false);
    expect(fav.state.error).toBe('标签「重要」已存在');
    expect(await fav.renameTag('missing', 'x')).toBe(false);
    expect(fav.state.error).toBe('标签不存在或已被删除');
    expect(api.renameTag).not.toHaveBeenCalled();

    // 仅大小写变化 → 视为未变，幂等不发请求
    expect(await fav.renameTag('t1', '工作')).toBe(true);
    expect(api.renameTag).not.toHaveBeenCalled();

    expect(await fav.renameTag('t1', '  项目  2026 ')).toBe(true);
    expect(api.renameTag).toHaveBeenCalledWith({ domain: 'personal_new', cloudId: '' }, 't1', '项目 2026');
    expect(fav.state.bucket.tags.find((t) => t.id === 't1')?.name).toBe('项目 2026');
    // 重命名不换 id，文件上的标签跟随
    expect(fav.tagsOf('f1').map((t) => t.name)).toEqual(['项目 2026']);
  });

  it('renameTag 失败时回滚名称', async () => {
    fav.state.bucket = bucket({ tags: [tag('t1', '工作')] });
    api.renameTag.mockRejectedValue(new Error('ERR_FAVORITES_IO:rename failed'));
    expect(await fav.renameTag('t1', '新名字')).toBe(false);
    expect(fav.state.bucket.tags[0].name).toBe('工作');
    expect(fav.state.error).toBe('rename failed');
  });

  it('deleteTag：移除标签定义、清理所有文件上的引用与筛选中的 tagId；只删空了的 fileTags 项', async () => {
    fav.state.bucket = bucket({
      tags: [tag('t1', '工作'), tag('t2', '重要')],
      fileTags: { f1: ['t1'], f2: ['t1', 't2'], f3: ['t2'] },
    });
    fav.toggleTagFilter('t1');
    fav.toggleTagFilter('t2');
    api.deleteTag.mockImplementation((_s, id: string) =>
      Promise.resolve(
        echo((b) => {
          b.tags = b.tags.filter((t) => t.id !== id);
          for (const fid of Object.keys(b.fileTags)) {
            const kept = b.fileTags[fid].filter((x) => x !== id);
            if (kept.length) b.fileTags[fid] = kept;
            else delete b.fileTags[fid];
          }
        }),
      ),
    );
    expect(await fav.deleteTag('t1')).toBe(true);
    expect(fav.state.bucket.tags.map((t) => t.id)).toEqual(['t2']);
    expect(fav.state.bucket.fileTags).toEqual({ f2: ['t2'], f3: ['t2'] });
    expect(fav.state.filter.tagIds).toEqual(['t2']);
    expect(api.deleteTag).toHaveBeenCalledWith({ domain: 'personal_new', cloudId: '' }, 't1');

    expect(await fav.deleteTag('t1')).toBe(false);
    expect(fav.state.error).toBe('标签不存在或已被删除');
  });

  it('deleteTag 失败时回滚桶与筛选', async () => {
    const before = bucket({ tags: [tag('t1', '工作'), tag('t2', '重要')], fileTags: { f1: ['t1', 't2'] } });
    fav.state.bucket = before;
    fav.toggleTagFilter('t1');
    api.deleteTag.mockRejectedValue(new Error('ERR_FAVORITES_IO:delete failed'));
    expect(await fav.deleteTag('t1')).toBe(false);
    expect(fav.state.bucket.tags.map((t) => t.id)).toEqual(['t1', 't2']);
    expect(fav.state.bucket.fileTags).toEqual({ f1: ['t1', 't2'] });
    expect(fav.state.filter.tagIds).toEqual(['t1']);
    expect(fav.state.error).toBe('delete failed');
  });
});

describe('文件 ↔ 标签：多标签 / 去重 / 上限 / 幂等 / 失败回滚', () => {
  beforeEach(() => {
    fav.state.bucket = bucket({ tags: [tag('t1', '工作'), tag('t2', '重要'), tag('t3', '待办')] });
    api.setFileTags.mockImplementation((_s, fileId: string, tagIds: string[]) =>
      Promise.resolve(
        echo((b) => {
          if (tagIds.length) b.fileTags[fileId] = [...tagIds];
          else delete b.fileTags[fileId];
        }),
      ),
    );
  });

  it('setFileTags 剔除未知 id 与重复 id；空数组清空该文件标签（不影响收藏）', async () => {
    fav.state.bucket.favorites['f1'] = { fileId: 'f1', name: 'f1', isDir: false, dirPath: '', favoritedAt: 1 };
    expect(await fav.setFileTags('f1', ['t2', 't2', 'ghost', 't1'])).toBe(true);
    expect(api.setFileTags).toHaveBeenCalledWith({ domain: 'personal_new', cloudId: '' }, 'f1', ['t2', 't1']);
    expect(fav.state.bucket.fileTags['f1']).toEqual(['t2', 't1']);
    expect(fav.isFavorite('f1')).toBe(true);

    expect(await fav.setFileTags('f1', [])).toBe(true);
    expect(fav.state.bucket.fileTags['f1']).toBeUndefined();
    expect(fav.state.bucket.fileTags).toEqual({});
    expect(fav.isFavorite('f1')).toBe(true);
  });

  it(`单个文件超过 ${MAX_TAGS_PER_FILE} 个标签被拒绝且不发请求`, async () => {
    fav.state.bucket.tags = Array.from({ length: MAX_TAGS_PER_FILE + 1 }, (_, i) => tag(`x${i}`, `标签${i}`));
    const ids = fav.state.bucket.tags.map((t) => t.id);
    expect(await fav.setFileTags('f1', ids)).toBe(false);
    expect(fav.state.error).toBe(`单个文件最多 ${MAX_TAGS_PER_FILE} 个标签`);
    expect(api.setFileTags).not.toHaveBeenCalled();
  });

  it('addTagToFile：重复添加幂等不发请求；未知标签拒绝；超过上限拒绝', async () => {
    expect(await fav.addTagToFile('f1', 'ghost')).toBe(false);
    expect(fav.state.error).toBe('标签不存在或已被删除');
    expect(await fav.addTagToFile('f1', 't1')).toBe(true);
    expect(api.setFileTags).toHaveBeenCalledTimes(1);
    expect(await fav.addTagToFile('f1', 't1')).toBe(true);
    expect(api.setFileTags).toHaveBeenCalledTimes(1); // 幂等
    expect(await fav.addTagToFile('f1', 't2')).toBe(true);
    expect(api.setFileTags).toHaveBeenLastCalledWith({ domain: 'personal_new', cloudId: '' }, 'f1', ['t1', 't2']);

    // 填满到 20 个
    fav.state.bucket.tags = Array.from({ length: MAX_TAGS_PER_FILE + 1 }, (_, i) => tag(`x${i}`, `标签${i}`));
    fav.state.bucket.fileTags['f2'] = Array.from({ length: MAX_TAGS_PER_FILE }, (_, i) => `x${i}`);
    api.setFileTags.mockClear();
    expect(await fav.addTagToFile('f2', `x${MAX_TAGS_PER_FILE}`)).toBe(false);
    expect(fav.state.error).toBe(`单个文件最多 ${MAX_TAGS_PER_FILE} 个标签`);
    expect(api.setFileTags).not.toHaveBeenCalled();
  });

  it('removeTagFromFile：不存在时幂等不发请求；存在时移除并只保留其余', async () => {
    fav.state.bucket.tags = [tag('t1', '工作'), tag('t2', '重要')];
    expect(await fav.removeTagFromFile('f1', 't1')).toBe(true);
    expect(api.setFileTags).not.toHaveBeenCalled();
    await fav.addTagToFile('f1', 't2');
    await fav.addTagToFile('f1', 't1');
    expect(fav.state.bucket.fileTags['f1']).toEqual(['t2', 't1']);
    expect(await fav.removeTagFromFile('f1', 't2')).toBe(true);
    expect(fav.state.bucket.fileTags['f1']).toEqual(['t1']);
    expect(await fav.removeTagFromFile('f1', 't1')).toBe(true);
    expect(fav.state.bucket.fileTags['f1']).toBeUndefined();
  });

  it('POST 失败回滚乐观更新并给出错误', async () => {
    api.setFileTags.mockRejectedValue(new Error('ERR_FAVORITES_IO:打标签失败'));
    expect(await fav.addTagToFile('f9', 't1')).toBe(false);
    expect(fav.state.bucket.fileTags['f9']).toBeUndefined();
    expect(fav.state.error).toBe('打标签失败');
    expect(fav.tagsOf('f9')).toEqual([]);
  });

  it('setTagForFiles 批量添加/移除；createTagAndAssign 复用同名已有标签不重复创建', async () => {
    api.createTag.mockImplementation((_s, name: string) => Promise.resolve(echo((b) => { b.tags.push(tag(`new-${b.tags.length}`, name)); })));
    const fs = [file('a1'), file('a2')];
    expect(await fav.setTagForFiles(fs, 't1', true)).toBe(true);
    expect(fav.tagsOf('a1').map((t) => t.name)).toEqual(['工作']);
    expect(fav.tagsOf('a2').map((t) => t.name)).toEqual(['工作']);
    expect(await fav.setTagForFiles(fs, 't1', false)).toBe(true);
    expect(fav.state.bucket.fileTags).toEqual({});

    expect(await fav.createTagAndAssign('  新标签  ', fs)).toBe(true);
    expect(api.createTag).toHaveBeenCalledTimes(1);
    expect(api.createTag).toHaveBeenCalledWith({ domain: 'personal_new', cloudId: '' }, '新标签');
    const created = fav.state.bucket.tags.find((t) => t.name === '新标签');
    expect(created).toBeTruthy();
    expect(fav.tagsOf('a1').map((t) => t.name)).toEqual(['新标签']);

    // 同名（忽略大小写）已存在 → 复用，不再 createTag
    api.createTag.mockClear();
    expect(await fav.createTagAndAssign('工作 ', [file('a3')])).toBe(true);
    expect(api.createTag).not.toHaveBeenCalled();
    expect(fav.tagsOf('a3').map((t) => t.name)).toEqual(['工作']);

    // 非法名字不发任何请求
    api.setFileTags.mockClear();
    expect(await fav.createTagAndAssign('   ', [file('a4')])).toBe(false);
    expect(api.setFileTags).not.toHaveBeenCalled();
    expect(fav.state.error).toBe('标签名不能为空');
  });

  it('标签使用计数与 tagsOf 只返回仍存在的标签', async () => {
    fav.state.bucket.tags = [tag('t1', '工作'), tag('t2', '重要')];
    fav.state.bucket.fileTags = { a: ['t1'], b: ['t1', 't2'], c: ['ghost', 't2'] };
    expect(fav.tagUsageCount('t1')).toBe(2);
    expect(fav.tagUsageCount('t2')).toBe(2);
    expect(fav.tagsOf('c').map((t) => t.id)).toEqual(['t2']);
    expect(fav.tagUsageCount('nope')).toBe(0); // 未知标签计数为 0（ghost 引用按原样计数，真实桶不会出现）
  });
});

describe('作用域隔离与加载（账号由后端推导 × 域 × cloudId）', () => {
  it('syncScope 传域与 cloudId：family/group 透传 cloudId，其它域收敛为空串', async () => {
    api.get.mockImplementation((scope) => Promise.resolve(bucket({ tags: [tag('t1', `标签@${scope.domain}:${scope.cloudId || ''}`)] })));
    await fav.syncScope('family', ' c1 ');
    expect(api.get).toHaveBeenLastCalledWith({ domain: 'family', cloudId: 'c1' });
    expect(fav.state.bucket.tags[0].name).toBe('标签@family:c1');
    expect(fav.state.loaded).toBe(true);

    await fav.syncScope('personal_new', 'ignored');
    expect(api.get).toHaveBeenLastCalledWith({ domain: 'personal_new', cloudId: null });
    expect(fav.state.bucket.tags[0].name).toBe('标签@personal_new:');

    // 同作用域已加载 → 幂等不再请求
    api.get.mockClear();
    await fav.syncScope('personal_new', 'whatever');
    expect(api.get).not.toHaveBeenCalled();
  });

  it('切换作用域会清空筛选与对话框状态，并各自读取不同桶', async () => {
    fav.state.loaded = false;
    api.get.mockResolvedValueOnce(bucket({ tags: [tag('t1', '工作')], fileTags: { f1: ['t1'] } }));
    await fav.syncScope('personal_new', '');
    fav.toggleStarFilter();
    fav.toggleTagFilter('t1');
    fav.openManager();
    expect(fav.filterActive.value).toBe(true);
    expect(fav.state.managerOpen).toBe(true);

    api.get.mockResolvedValueOnce(bucket({ tags: [tag('t2', '重要')] }));
    await fav.syncScope('family', 'c2');
    expect(fav.state.filter).toEqual({ starredOnly: false, tagIds: [], match: 'any' });
    expect(fav.state.managerOpen).toBe(false);
    expect(fav.filterActive.value).toBe(false);
    expect(fav.state.bucket.tags.map((t) => t.id)).toEqual(['t2']);
    expect(fav.tagsOf('f1')).toEqual([]); // A 域标签不串到 B 域
  });

  it('share 域：不调用后端，清空桶与筛选', async () => {
    fav.state.bucket = bucket({ tags: [tag('t1', '工作')] });
    await fav.syncScope('share', '');
    expect(api.get).not.toHaveBeenCalled();
    expect(fav.state.bucket).toEqual(emptyFavoritesBucket());
    expect(fav.state.loaded).toBe(true);
    expect(fav.state.loading).toBe(false);
    expect(fav.openManager()).toBeUndefined();
    expect(fav.state.managerOpen).toBe(false);
    expect(fav.state.error).toContain('分享浏览视图不支持本机收藏与标签');
  });

  it('过期的加载响应被丢弃（快速切换作用域时旧桶不覆盖新桶）', async () => {
    fav.state.loaded = false;
    let resolveOld!: (b: FavoritesBucket) => void;
    api.get.mockImplementationOnce(() => new Promise<FavoritesBucket>((r) => { resolveOld = r; }));
    api.get.mockResolvedValueOnce(bucket({ tags: [tag('new', '新域')] }));
    const p1 = fav.syncScope('personal_new', '');
    const p2 = fav.syncScope('family', 'c9');
    await p2;
    resolveOld(bucket({ tags: [tag('old', '旧域')] }));
    await p1;
    expect(fav.state.bucket.tags.map((t) => t.id)).toEqual(['new']);
    expect(fav.state.scope).toEqual({ domain: 'family', cloudId: 'c9' });
    expect(fav.state.loading).toBe(false);
  });

  it('加载失败保留空桶并暴露错误；已加载后同作用域不再重复请求', async () => {
    fav.state.loaded = false;
    api.get.mockRejectedValueOnce(new Error('ERR_FAVORITES_IO:读盘失败'));
    await fav.syncScope('personal_new', '');
    expect(fav.state.loaded).toBe(true);
    expect(fav.state.error).toBe('读盘失败');
    api.get.mockClear();
    await fav.syncScope('personal_new', '');
    expect(api.get).not.toHaveBeenCalled();
  });

  it('加载后剔除已不存在的标签筛选 id', async () => {
    fav.state.scope = { domain: 'family', cloudId: 'c1' };
    fav.state.loaded = false;
    fav.state.filter.tagIds = ['gone', 't1'];
    api.get.mockResolvedValueOnce(bucket({ tags: [tag('t1', '工作')] }));
    await fav.syncScope('family', 'c1');
    expect(fav.state.filter.tagIds).toEqual(['t1']);
  });

  it('resetFavorites 清空内存桶、筛选、对话框与错误（登出/切换账号用）', () => {
    fav.state.bucket = bucket({ tags: [tag('t1', '工作')], fileTags: { f: ['t1'] }, favorites: { f: { fileId: 'f', name: 'f', isDir: false, dirPath: '', favoritedAt: 1 } } });
    fav.toggleStarFilter();
    fav.toggleTagFilter('t1');
    fav.openTagDialog([file('f')]);
    fav.openManager();
    fav.state.error = 'boom';
    fav.resetFavorites();
    expect(fav.state.bucket).toEqual(emptyFavoritesBucket());
    expect(fav.state.filter).toEqual({ starredOnly: false, tagIds: [], match: 'any' });
    expect(fav.state.tagDialogOpen).toBe(false);
    expect(fav.state.tagTargets).toEqual([]);
    expect(fav.state.managerOpen).toBe(false);
    expect(fav.state.error).toBe('');
    expect(fav.state.loaded).toBe(false);
    expect(fav.state.scope).toEqual({ domain: 'personal_new', cloudId: '' });
  });
});
