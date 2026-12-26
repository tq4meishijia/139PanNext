import { describe, expect, it } from 'vitest';
import type { SearchFileItem } from '../types/api';
import {
  buildSearchResultLocation,
  isRootParentId,
  normalizeSearchKeyword,
  searchItemToFileItem,
  searchTypeLabel,
  SEARCH_KEYWORD_MAX_CHARS,
  validateSearchKeyword,
} from './search';

function sitem(over: Partial<SearchFileItem>): SearchFileItem {
  return {
    id: 'f1',
    name: '报告.pdf',
    isDir: false,
    type: '1',
    category: 'file',
    parentFileId: 'd1',
    namePath: '/照片/报告.pdf',
    idPath: '/d1/f1',
    size: 1234,
    updated: '2026-12-01 10:00:00',
    ...over,
  };
}

describe('F05 normalizeSearchKeyword', () => {
  it('去首尾空白且保留内部字符；非字符串回退为空串', () => {
    expect(normalizeSearchKeyword('  年度 报告  ')).toBe('年度 报告');
    expect(normalizeSearchKeyword('')).toBe('');
    expect(normalizeSearchKeyword('   \t\n ')).toBe('');
    expect(normalizeSearchKeyword(null)).toBe('');
    expect(normalizeSearchKeyword(undefined)).toBe('');
    expect(normalizeSearchKeyword(123)).toBe('');
  });
});

describe('F05 validateSearchKeyword', () => {
  it('空关键词不是错误（回到原视图语义）', () => {
    expect(validateSearchKeyword('')).toEqual({ keyword: '', error: '' });
    expect(validateSearchKeyword('   ')).toEqual({ keyword: '', error: '' });
    expect(validateSearchKeyword(null)).toEqual({ keyword: '', error: '' });
  });

  it('中文与特殊字符原样透传', () => {
    for (const kw of ['报告', '2026 年度总结', 'a/b\\c?d*e', '100%完成', '😀 表情', 'a+b&c=d']) {
      expect(validateSearchKeyword(kw)).toEqual({ keyword: kw, error: '' });
    }
  });

  it('长度按 Unicode 码点计数：100 字符通过、101 字符报错', () => {
    const k100 = '报'.repeat(SEARCH_KEYWORD_MAX_CHARS);
    expect(validateSearchKeyword(k100).error).toBe('');
    const k101 = '报'.repeat(SEARCH_KEYWORD_MAX_CHARS + 1);
    const r = validateSearchKeyword(k101);
    expect(r.keyword).toHaveLength(101);
    expect(r.error).toContain('过长');
    expect(r.error).toContain(String(SEARCH_KEYWORD_MAX_CHARS));

    // 多为代理对的表情按码点计数（100 个表情 = 200 个 UTF-16 单元，但仍合法）
    const emoji100 = '😀'.repeat(SEARCH_KEYWORD_MAX_CHARS);
    expect(emoji100.length).toBe(200);
    expect(validateSearchKeyword(emoji100).error).toBe('');
    expect(validateSearchKeyword('😀'.repeat(101)).error).toContain('过长');
  });

  it('拒绝控制字符并提示非法', () => {
    for (const kw of ['a\u0000b', 'line\nbreak', 'tab\there', 'del\u007f']) {
      const r = validateSearchKeyword(kw);
      expect(r.error).toBe('搜索关键词包含非法控制字符');
    }
    // 首尾控制字符被 trim 后不可见：内部保留并拦截
    expect(validateSearchKeyword('  x\u0001 ').error).toBe('搜索关键词包含非法控制字符');
  });
});

describe('F05 isRootParentId', () => {
  it('识别根目录的多种表示', () => {
    for (const id of ['', 'root', 'ROOT', '/', '0', 'null', 'undefined', null, undefined]) {
      expect(isRootParentId(id)).toBe(true);
    }
    for (const id of ['d1', '/d1', '123', 'folder-1']) {
      expect(isRootParentId(id)).toBe(false);
    }
  });
});

describe('F05 searchItemToFileItem', () => {
  it('映射为既有 FileItem（下载/直链复用）', () => {
    const fi = searchItemToFileItem(sitem({}));
    expect(fi).toEqual({
      id: 'f1',
      name: '报告.pdf',
      size: 1234,
      isDir: false,
      created: '',
      updated: '2026-12-01 10:00:00',
      thumb: '',
      path: null,
      md5: null,
    });
  });

  it('名字缺失用 id、非法大小归零、文件夹 isDir 保留', () => {
    const fi = searchItemToFileItem(
      sitem({ id: 'd9', name: '', isDir: true, size: Number.NaN, updated: '' }),
    );
    expect(fi.name).toBe('d9');
    expect(fi.size).toBe(0);
    expect(fi.isDir).toBe(true);
    expect(fi.updated).toBe('');
    expect(searchItemToFileItem(sitem({ size: -5 })).size).toBe(0);
    expect(searchItemToFileItem(sitem({ size: 0 })).size).toBe(0);
  });
});

describe('F05 searchTypeLabel', () => {
  it('三种筛选的展示文案', () => {
    expect(searchTypeLabel('all')).toBe('全部');
    expect(searchTypeLabel('folder')).toBe('仅文件夹');
    expect(searchTypeLabel('file')).toBe('仅文件');
  });
});

describe('F05 buildSearchResultLocation', () => {
  it('文件夹：以结果 fileId 作为目标目录 folderId', () => {
    const { crumbs } = buildSearchResultLocation(
      sitem({ id: 'd1', name: '照片', isDir: true, parentFileId: 'root', namePath: '/照片', idPath: '/d1' }),
    );
    expect(crumbs).toEqual([
      { name: '根目录', path: '/' },
      { name: '照片', path: '/照片', folderId: 'd1' },
    ]);
  });

  it('文件：定位到所在目录，末级用 parentFileId、中间层由 idPath 对齐', () => {
    const { crumbs } = buildSearchResultLocation(
      sitem({
        id: 'f42',
        name: '报告.pdf',
        isDir: false,
        parentFileId: 'd2',
        namePath: '/我的文档/2026/报告.pdf',
        idPath: '/root/a/b/f42',
      }),
    );
    expect(crumbs.map((c) => c.name)).toEqual(['根目录', '我的文档', '2026']);
    expect(crumbs[0].folderId).toBeUndefined();
    expect(crumbs[1]).toEqual({ name: '我的文档', path: '/我的文档', folderId: 'a' });
    expect(crumbs[2]).toEqual({ name: '2026', path: '/我的文档/2026', folderId: 'd2' });
  });

  it('旧式 idPath（/root/a/b/c42）比 namePath 多一段时仍对齐祖先 ID，末级用 parentFileId', () => {
    const { crumbs } = buildSearchResultLocation(
      sitem({
        id: 'c42',
        name: '报告.docx',
        parentFileId: 'p-b',
        namePath: '/我的文档/2026/报告.docx',
        idPath: '/root/a/b/c42',
      }),
    );
    // 去掉自身 c42 后只剩 a/b 对齐两个祖先目录（root 为多余的根前缀）
    expect(crumbs.map((c) => [c.name, c.folderId])).toEqual([
      ['根目录', undefined],
      ['我的文档', 'a'],
      ['2026', 'p-b'],
    ]);
  });

  it('namePath 缺条目名时把条目名补在末尾（文件定位父目录不变）', () => {
    const f = buildSearchResultLocation(
      sitem({ id: 'f1', name: '报告.pdf', isDir: false, parentFileId: 'd1', namePath: '/照片', idPath: '/d1/f1' }),
    );
    expect(f.crumbs.map((c) => c.name)).toEqual(['根目录', '照片']);
    expect(f.crumbs[1].folderId).toBe('d1');

    const d = buildSearchResultLocation(
      sitem({ id: 'd1', name: '照片', isDir: true, parentFileId: 'root', namePath: '', idPath: '/d1' }),
    );
    expect(d.crumbs.map((c) => c.name)).toEqual(['根目录', '照片']);
    expect(d.crumbs[1].folderId).toBe('d1');
  });

  it('文件直接位于根目录（parentFileId 为 root/"/"/空）时目标为根且不伪造 folderId', () => {
    for (const rootId of ['root', '/', '', '0']) {
      const { crumbs } = buildSearchResultLocation(
        sitem({ id: 'f0', name: 'root.txt', parentFileId: rootId, namePath: '/root.txt', idPath: '/f0' }),
      );
      expect(crumbs).toEqual([{ name: '根目录', path: '/' }]);
    }
  });

  it('文件完全没有路径信息但 parentFileId 非根：落到「所在目录」并按 parentFileId 打开', () => {
    const { crumbs } = buildSearchResultLocation(
      sitem({ id: 'f9', name: '神秘.bin', parentFileId: 'd7', namePath: '', idPath: '' }),
    );
    expect(crumbs).toEqual([
      { name: '根目录', path: '/' },
      { name: '所在目录', path: '', folderId: 'd7' },
    ]);
  });

  it('文件完全没有路径信息且父目录为根：只回根目录', () => {
    const { crumbs } = buildSearchResultLocation(
      sitem({ id: 'f9', name: '', parentFileId: 'root', namePath: '', idPath: '' }),
    );
    expect(crumbs).toEqual([{ name: '根目录', path: '/' }]);
  });

  it('idPath 缺层级不会错配祖先 ID（缺的层不带 folderId，由后端按名称路径 resolve）', () => {
    const { crumbs } = buildSearchResultLocation(
      sitem({
        id: 'f7',
        name: 'a.png',
        parentFileId: 'p-z',
        namePath: '/A/B/C/a.png',
        idPath: '/only-own-id/f7',
      }),
    );
    // /A/B/C 三个祖先目录：只有最靠近自身的 1 个祖先 ID 可对齐（对齐到 C）
    expect(crumbs.map((c) => c.name)).toEqual(['根目录', 'A', 'B', 'C']);
    expect(crumbs[1].folderId).toBeUndefined();
    expect(crumbs[2].folderId).toBeUndefined();
    // 末级始终是 parentFileId（权威字段）
    expect(crumbs[3].folderId).toBe('p-z');
  });

  it('文件夹缺失 parent 链时中间层也不伪造 folderId，末级用自身 id', () => {
    const { crumbs } = buildSearchResultLocation(
      sitem({ id: 'd5', name: '子目录', isDir: true, parentFileId: '', namePath: '/A/B/子目录', idPath: '/d5' }),
    );
    expect(crumbs.map((c) => [c.name, c.path, c.folderId])).toEqual([
      ['根目录', '/', undefined],
      ['A', '/A', undefined],
      ['B', '/A/B', undefined],
      ['子目录', '/A/B/子目录', 'd5'],
    ]);
  });
});
