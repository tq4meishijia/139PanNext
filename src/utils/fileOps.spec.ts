import { describe, expect, it } from 'vitest';
import type { FileItem } from '../types/api';
import {
  filterItems,
  isInvalidMoveTarget,
  joinRemotePath,
  parentRemotePath,
  rangeSelection,
  sortItems,
  summarizeBatch,
  toggleSelection,
  validateFileName,
} from './fileOps';
import { currentCrumb, pushCrumb, sliceCrumbsTo } from './breadcrumb';

function item(id: string, name: string, isDir = false, size = 0, updated = '2026-01-01T00:00:00Z'): FileItem {
  return { id, name, isDir, size, updated, created: updated, thumb: '' };
}

describe('文件排序、过滤与选择', () => {
  const list = [
    item('1', 'b.txt', false, 100, '2026-01-02'),
    item('2', '设计资料', true),
    item('3', 'A.txt', false, 500, '2026-01-03'),
    item('4', '照片', true),
  ];

  it('排序时文件夹始终在文件前（升序与降序均如此）', () => {
    const asc = sortItems(list, { key: 'name', dir: 'asc' });
    expect(asc.slice(0, 2).every((x) => x.isDir)).toBe(true);
    expect(asc.slice(2).every((x) => !x.isDir)).toBe(true);
    const desc = sortItems(list, { key: 'name', dir: 'desc' });
    expect(desc[0].isDir && desc[1].isDir).toBe(true);
  });

  it('按大小与修改时间升降序', () => {
    const bySizeDesc = sortItems(list, { key: 'size', dir: 'desc' });
    const filesOnly = bySizeDesc.filter((x) => !x.isDir);
    expect(filesOnly.map((x) => x.name)).toEqual(['A.txt', 'b.txt']);
    const byTimeDesc = sortItems(list, { key: 'time', dir: 'desc' }).filter((x) => !x.isDir);
    expect(byTimeDesc[0].name).toBe('A.txt');
  });

  it('不修改原数组（返回新数组）', () => {
    const copy = [...list];
    sortItems(list, { key: 'size', dir: 'desc' });
    expect(list).toEqual(copy);
  });

  it('搜索过滤大小写不敏感且忽略首尾空格', () => {
    expect(filterItems(list, '  a.TXT ').map((x) => x.name)).toEqual(['A.txt']);
    expect(filterItems(list, '照片').map((x) => x.name)).toEqual(['照片']);
    expect(filterItems(list, '')).toHaveLength(4);
  });

  it('多选切换与 Shift 范围选择', () => {
    expect(toggleSelection(['a'], 'b', true)).toEqual(['a', 'b']);
    expect(toggleSelection(['a', 'b'], 'a', false)).toEqual(['b']);
    const sel = rangeSelection(['1', '2', '3', '4'], '1', '3', []);
    expect(sel).toEqual(['1', '2', '3']);
    const selRev = rangeSelection(['1', '2', '3', '4'], '4', '2', []);
    expect(selRev).toEqual(['2', '3', '4']);
  });
});

describe('文件名与移动预检', () => {
  it('文件名合法性校验：空、非法字符、结尾点空格、超长、重名', () => {
    expect(validateFileName('   ')).toContain('不能为空');
    expect(validateFileName('a/b.txt')).toContain('不能包含');
    expect(validateFileName('bad\\name')).toContain('不能包含');
    expect(validateFileName('test.')).toContain('点号');
    expect(validateFileName('x'.repeat(181))).toContain('180');
    expect(validateFileName('报告', ['报告'])).toContain('同名');
    expect(validateFileName('正常 名称.txt', ['报告'])).toBe('');
  });

  it('路径拼接与父路径计算', () => {
    expect(joinRemotePath('/', 'a')).toBe('/a');
    expect(joinRemotePath('/dir/', 'a')).toBe('/dir/a');
    expect(parentRemotePath('/a/b')).toBe('/a');
    expect(parentRemotePath('/a')).toBe('/');
  });

  it('禁止移动/复制进自身或子目录，禁止移动到原目录', () => {
    const src = [{ name: '项目', isDir: true }];
    expect(isInvalidMoveTarget(src, '/work', '/work/项目/子目录', false)).toContain('自己或其子文件夹');
    expect(isInvalidMoveTarget(src, '/work', '/work/项目', true)).toContain('自己或其子文件夹');
    expect(isInvalidMoveTarget(src, '/work', '/work', false)).not.toBe('');
    expect(isInvalidMoveTarget(src, '/work', '/work', true)).toBe('');
    expect(isInvalidMoveTarget(src, '/work', 'relative/path', true)).toContain('绝对路径');
  });

  it('批量结果汇总：全成 / 部分成功 / 全败', () => {
    const ok = summarizeBatch({ total: 2, succeeded: 2, failed: [] }, '移动');
    expect(ok.allOk).toBe(true);
    const part = summarizeBatch(
      { total: 3, succeeded: 2, failed: [{ path: '/a', error: 'ERR_API:权限不足' }] },
      '移动',
    );
    expect(part.allOk).toBe(false);
    expect(part.title).toContain('成功 2 项，失败 1 项');
    expect(part.title).toContain('权限不足');
    expect(part.details[0].reason).toBe('权限不足');
    const allFail = summarizeBatch({ total: 1, succeeded: 0, failed: [{ path: 'x', error: 'ERR_NOT_FOUND:不存在' }] }, '删除');
    expect(allFail.title).toContain('均未完成');
  });
});

describe('面包屑栈操作（不可变）', () => {
  it('push / slice / current 返回正确层级', () => {
    const s0 = [{ name: '根目录', path: '/' }];
    const s1 = pushCrumb(s0, { name: '工作', path: '/工作', folderId: 'f1' });
    expect(s0).toHaveLength(1);
    expect(currentCrumb(s1).name).toBe('工作');
    expect(sliceCrumbsTo(s1, 0)).toEqual(s0);
    expect(currentCrumb([]).path).toBe('/');
  });
});
