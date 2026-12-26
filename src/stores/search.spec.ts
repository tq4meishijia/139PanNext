import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { SearchFileItem, SearchFilesResult } from '../types/api';
import { cloudApi } from '../api/cloud';
import { useSearchStore } from './search';
import { SEARCH_DEBOUNCE_MS, SEARCH_PAGE_SIZE } from '../utils/search';

vi.mock('../api/cloud', () => ({
  cloudApi: {
    searchFiles: vi.fn(),
  },
}));

const searchFiles = vi.mocked(cloudApi.searchFiles);

function item(id: string, over: Partial<SearchFileItem> = {}): SearchFileItem {
  return {
    id,
    name: `${id}.txt`,
    isDir: false,
    type: '1',
    category: 'file',
    parentFileId: 'd0',
    namePath: `/${id}.txt`,
    idPath: `/d0/${id}`,
    size: 10,
    updated: '2026-12-01 00:00:00',
    ...over,
  };
}

function result(over: Partial<SearchFilesResult> = {}): SearchFilesResult {
  return {
    keyword: '报告',
    page: 1,
    pageSize: SEARCH_PAGE_SIZE,
    startNum: 1,
    stopNum: SEARCH_PAGE_SIZE,
    total: 2,
    count: 2,
    hasMore: false,
    totalExact: true,
    typeFilter: 'all',
    items: [item('a'), item('b')],
    ...over,
  };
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

async function flush(times = 6): Promise<void> {
  for (let i = 0; i < times; i++) await Promise.resolve();
}

describe('F05 search store（全盘搜索）', () => {
  const search = useSearchStore();

  beforeEach(() => {
    vi.useFakeTimers();
    searchFiles.mockReset();
    search.close();
    Object.assign(search.state, {
      query: '',
      keyword: '',
      active: false,
      loading: false,
      loadingMore: false,
      items: [],
      page: 0,
      pageSize: SEARCH_PAGE_SIZE,
      total: 0,
      totalExact: false,
      hasMore: false,
      typeFilter: 'all',
      error: '',
      errorCode: '',
      searched: false,
      appendFailed: false,
    });
  });

  afterEach(() => {
    search.close();
    vi.useRealTimers();
  });

  it('防抖：300ms 内的连续输入只发一次请求，且 wait 期间不请求', async () => {
    searchFiles.mockResolvedValue(result());
    search.setQuery('报');
    expect(search.state.active).toBe(true);
    expect(search.state.loading).toBe(true);
    expect(searchFiles).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS - 1);
    expect(searchFiles).not.toHaveBeenCalled();

    search.setQuery('报告');
    await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS - 1);
    expect(searchFiles).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(1);
    await flush();
    expect(searchFiles).toHaveBeenCalledTimes(1);
    expect(searchFiles).toHaveBeenCalledWith({
      keyword: '报告',
      fileType: 'all',
      page: 1,
      pageSize: SEARCH_PAGE_SIZE,
    });
    expect(search.state.items.map((i) => i.id)).toEqual(['a', 'b']);
    expect(search.state.total).toBe(2);
    expect(search.state.totalExact).toBe(true);
    expect(search.state.loading).toBe(false);
    expect(search.state.searched).toBe(true);
    expect(search.state.hasMore).toBe(false);
    expect(search.state.page).toBe(1);
  });

  it('输入被 trim 后作为关键词；仅空白立即回到原视图且不发请求', async () => {
    search.setQuery('  年度 报告  ');
    expect(search.state.keyword).toBe('年度 报告');
    await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
    await flush();
    expect(searchFiles).toHaveBeenCalledWith({
      keyword: '年度 报告',
      fileType: 'all',
      page: 1,
      pageSize: SEARCH_PAGE_SIZE,
    });

    searchFiles.mockClear();
    search.setQuery('    ');
    expect(search.state.active).toBe(false);
    expect(search.state.keyword).toBe('');
    expect(search.state.items).toEqual([]);
    expect(search.state.error).toBe('');
    await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS * 2);
    expect(searchFiles).not.toHaveBeenCalled();
  });

  it('Enter（searchNow）跳过防抖立即请求；随后到期的防抖不会重复请求', async () => {
    searchFiles.mockResolvedValue(result());
    search.setQuery('报告');
    search.searchNow();
    await flush();
    expect(searchFiles).toHaveBeenCalledTimes(1);
    expect(searchFiles).toHaveBeenCalledWith(expect.objectContaining({ keyword: '报告', page: 1 }));
    await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS * 2);
    await flush();
    expect(searchFiles).toHaveBeenCalledTimes(1);
  });

  it('中文/特殊字符关键词原样发送；超长或控制字符在本地拦截不发请求', async () => {
    searchFiles.mockResolvedValue(result());
    search.setQuery('a/b\\c?d*e😀');
    search.searchNow();
    await flush();
    expect(searchFiles).toHaveBeenCalledWith(expect.objectContaining({ keyword: 'a/b\\c?d*e😀' }));

    searchFiles.mockClear();
    search.setQuery('报'.repeat(101));
    await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS * 2);
    expect(searchFiles).not.toHaveBeenCalled();
    expect(search.state.active).toBe(true);
    expect(search.state.loading).toBe(false);
    expect(search.state.searched).toBe(true);
    expect(search.state.errorCode).toBe('ERR_PARAM');
    expect(search.state.error).toContain('过长');

    search.setQuery('a\u0001b');
    search.searchNow();
    await flush();
    expect(searchFiles).not.toHaveBeenCalled();
    expect(search.state.error).toBe('搜索关键词包含非法控制字符');
    expect(search.state.errorCode).toBe('ERR_PARAM');

    // 修正为合法关键词后错误被清除并正常搜索
    search.setQuery('合法');
    search.searchNow();
    await flush();
    expect(searchFiles).toHaveBeenCalledTimes(1);
    expect(search.state.error).toBe('');
    expect(search.state.items).toHaveLength(2);
  });

  it('竞态：旧关键词的慢响应晚到会被丢弃；关闭面板后在途响应也被丢弃', async () => {
    const slow = deferred<SearchFilesResult>();
    const fast = deferred<SearchFilesResult>();
    searchFiles.mockReturnValueOnce(slow.promise).mockReturnValueOnce(fast.promise);

    search.setQuery('旧');
    search.searchNow();
    search.setQuery('新');
    search.searchNow();
    expect(searchFiles).toHaveBeenCalledTimes(2);
    expect(searchFiles.mock.calls[1][0]).toMatchObject({ keyword: '新', page: 1 });

    fast.resolve(result({ keyword: '新', items: [item('new1')], total: 1 }));
    await flush();
    expect(search.state.items.map((i) => i.id)).toEqual(['new1']);
    expect(search.state.loading).toBe(false);

    // 旧请求此刻才回来：必须整体忽略（含错误响应）
    slow.reject(new Error('ERR_NETWORK:超时'));
    await flush();
    expect(search.state.keyword).toBe('新');
    expect(search.state.items.map((i) => i.id)).toEqual(['new1']);
    expect(search.state.error).toBe('');
    expect(search.state.loading).toBe(false);

    // 关闭后在途响应同样丢弃
    const inflight = deferred<SearchFilesResult>();
    searchFiles.mockReturnValueOnce(inflight.promise);
    search.setQuery('第三');
    search.searchNow();
    await flush();
    expect(search.state.loading).toBe(true);
    search.close();
    inflight.resolve(result({ items: [item('ghost')], total: 1 }));
    await flush();
    expect(search.state.active).toBe(false);
    expect(search.state.items).toEqual([]);
    expect(search.state.loading).toBe(false);
  });

  it('分页：加载更多按页码追加并按 id 去重；加载中忽略重复点击；无更多后不再请求', async () => {
    searchFiles
      .mockResolvedValueOnce(result({ items: [item('a'), item('b')], page: 1, total: 3, count: 3, hasMore: true }))
      .mockResolvedValueOnce(result({ items: [item('b'), item('c')], page: 2, total: 3, count: 3, hasMore: false }));

    search.setQuery('报告');
    search.searchNow();
    await flush();
    expect(search.state.hasMore).toBe(true);
    expect(search.state.total).toBe(3);

    const second = deferred<SearchFilesResult>();
    searchFiles.mockReturnValueOnce(second.promise);
    search.loadMore();
    expect(search.state.loadingMore).toBe(true);
    // 追加中重复调用被忽略
    search.loadMore();
    expect(searchFiles).toHaveBeenCalledTimes(2);
    expect(searchFiles.mock.calls[1][0]).toMatchObject({ keyword: '报告', page: 2, pageSize: SEARCH_PAGE_SIZE });

    second.resolve(result({ items: [item('b'), item('c')], page: 2, hasMore: false }));
    await flush();
    expect(search.state.items.map((i) => i.id)).toEqual(['a', 'b', 'c']);
    expect(search.state.page).toBe(2);
    expect(search.state.hasMore).toBe(false);
    expect(search.state.loadingMore).toBe(false);

    search.loadMore();
    await flush();
    expect(searchFiles).toHaveBeenCalledTimes(2);

    // 手动补第二页遗留的 mock 队列后进入下一个用例前清空
    searchFiles.mockReset();
  });

  it('首次加载失败：保留错误并标记已搜索，重试重新请求第 1 页并清掉错误', async () => {
    searchFiles.mockRejectedValueOnce(new Error('ERR_NETWORK:网络连接失败')).mockResolvedValueOnce(result());
    search.setQuery('报告');
    search.searchNow();
    await flush();
    expect(search.state.error).toBe('网络连接失败');
    expect(search.state.errorCode).toBe('ERR_NETWORK');
    expect(search.state.searched).toBe(true);
    expect(search.state.loading).toBe(false);
    expect(search.state.active).toBe(true);
    expect(search.state.items).toEqual([]);

    search.retry();
    await flush();
    expect(searchFiles).toHaveBeenCalledTimes(2);
    expect(searchFiles.mock.calls[1][0]).toMatchObject({ keyword: '报告', page: 1 });
    expect(search.state.error).toBe('');
    expect(search.state.items).toHaveLength(2);
    expect(search.state.loading).toBe(false);
  });

  it('追加失败：保留已加载条目并记录 appendFailed，重试只重试下一页而不是重建第 1 页', async () => {
    searchFiles.mockResolvedValueOnce(result({ items: [item('a')], page: 1, total: 2, hasMore: true }));
    search.setQuery('报告');
    search.searchNow();
    await flush();

    searchFiles.mockRejectedValueOnce(new Error('ERR_TIMEOUT:请求超时'));
    search.loadMore();
    await flush();
    expect(search.state.items.map((i) => i.id)).toEqual(['a']);
    expect(search.state.error).toBe('请求超时');
    expect(search.state.errorCode).toBe('ERR_TIMEOUT');
    expect(search.state.appendFailed).toBe(true);
    expect(search.state.loadingMore).toBe(false);
    expect(search.state.hasMore).toBe(true);

    searchFiles.mockResolvedValueOnce(result({ items: [item('b')], page: 2, total: 2, hasMore: false }));
    search.retry();
    await flush();
    expect(searchFiles).toHaveBeenCalledTimes(3);
    expect(searchFiles.mock.calls[2][0]).toMatchObject({ keyword: '报告', page: 2 });
    expect(search.state.items.map((i) => i.id)).toEqual(['a', 'b']);
    expect(search.state.error).toBe('');
    expect(search.state.appendFailed).toBe(false);
    expect(search.state.hasMore).toBe(false);
  });

  it('类型筛选：folder/file 透传 fileType 并重新搜索第 1 页；同值不重复请求；非法值归一为 all', async () => {
    searchFiles.mockResolvedValue(result());
    search.setQuery('报告');
    search.searchNow();
    await flush();
    expect(searchFiles).toHaveBeenCalledTimes(1);

    search.setTypeFilter('folder');
    await flush();
    expect(searchFiles).toHaveBeenCalledTimes(2);
    expect(searchFiles.mock.calls[1][0]).toMatchObject({ keyword: '报告', fileType: 'folder', page: 1 });
    search.setTypeFilter('folder');
    await flush();
    expect(searchFiles).toHaveBeenCalledTimes(2);

    search.setTypeFilter('file');
    await flush();
    expect(searchFiles).toHaveBeenCalledTimes(3);
    expect(searchFiles.mock.calls[2][0]).toMatchObject({ fileType: 'file', page: 1 });

    search.setTypeFilter('all');
    await flush();
    expect(searchFiles).toHaveBeenCalledTimes(4);
    expect(searchFiles.mock.calls[3][0]).toMatchObject({ fileType: 'all', page: 1 });

    search.setTypeFilter('bogus' as never);
    await flush();
    expect(searchFiles).toHaveBeenCalledTimes(4);
    expect(search.state.typeFilter).toBe('all');
  });

  it('类型筛选可返回空页但 hasMore 仍为 true（后端按全部类型计数）：面板可继续加载', async () => {
    searchFiles.mockResolvedValueOnce(
      result({ items: [], page: 1, typeFilter: 'folder', total: 5, totalExact: true, hasMore: true }),
    );
    search.setQuery('报告');
    search.searchNow();
    await flush();
    searchFiles.mockResolvedValueOnce(
      result({ items: [], page: 1, typeFilter: 'folder', total: 5, totalExact: true, hasMore: true }),
    );
    search.setTypeFilter('folder');
    await flush();
    expect(search.state.items).toEqual([]);
    expect(search.state.hasMore).toBe(true);
    expect(search.state.total).toBe(5);
    expect(search.state.typeFilter).toBe('folder');

    searchFiles.mockResolvedValueOnce(
      result({
        items: [item('dir1', { isDir: true, type: '2', category: 'folder' })],
        page: 2,
        typeFilter: 'folder',
        total: 5,
        hasMore: false,
      }),
    );
    search.loadMore();
    await flush();
    expect(searchFiles.mock.calls.at(-1)?.[0]).toMatchObject({ fileType: 'folder', page: 2 });
    expect(search.state.items.map((i) => i.id)).toEqual(['dir1']);
  });

  it('响应异常值稳健：total 缺失/负数回退已见条数，page 非法回退请求页，hasMore 强制布尔', async () => {
    searchFiles.mockResolvedValueOnce({
      ...result(),
      items: [item('a'), item('b'), item('c')],
      page: 0,
      total: -1,
      totalExact: false,
      hasMore: 1 as unknown as boolean,
    });
    search.setQuery('报告');
    search.searchNow();
    await flush();
    expect(search.state.total).toBe(3);
    expect(search.state.totalExact).toBe(false);
    expect(search.state.hasMore).toBe(true);
    expect(search.state.page).toBe(1);

    searchFiles.mockResolvedValueOnce({ ...result(), items: 'oops' as unknown as SearchFileItem[], total: undefined as unknown as number });
    search.setQuery('另一词');
    search.searchNow();
    await flush();
    expect(search.state.items).toEqual([]);
    expect(search.state.total).toBe(0);
    expect(search.state.hasMore).toBe(false);
  });

  it('后端错误码透传（未登录等）；错误文案不含被脱敏的手机号', async () => {
    searchFiles.mockRejectedValueOnce(new Error('ERR_AUTH:当前未登录，请先登录后再搜索'));
    search.setQuery('报告');
    search.searchNow();
    await flush();
    expect(search.state.errorCode).toBe('ERR_AUTH');
    expect(search.state.error).toBe('当前未登录，请先登录后再搜索');

    searchFiles.mockRejectedValueOnce(new Error('ERR_HTTP:上游错误 1**********'));
    search.setQuery('报告2');
    search.searchNow();
    await flush();
    expect(search.state.error).toBe('上游错误 1**********');
    expect(search.state.error).not.toMatch(/1[3-9]\d{9}/);
  });

  it('关键词修改会重置旧结果；搜索期间关闭再打开不会沿用旧条目', async () => {
    searchFiles.mockResolvedValueOnce(result({ items: [item('old')], total: 1 }));
    search.setQuery('旧词');
    search.searchNow();
    await flush();
    expect(search.state.items.map((i) => i.id)).toEqual(['old']);

    const pending = deferred<SearchFilesResult>();
    searchFiles.mockReturnValueOnce(pending.promise);
    search.setQuery('新词');
    search.searchNow();
    await flush();
    // 新关键词加载中：旧结果已清空，避免误把旧词结果标成新词
    expect(search.state.items).toEqual([]);
    expect(search.state.total).toBe(0);
    expect(search.state.loading).toBe(true);
    pending.resolve(result({ keyword: '新词', items: [item('new')], total: 1 }));
    await flush();
    expect(search.state.items.map((i) => i.id)).toEqual(['new']);
  });

  it('关闭：清空输入/关键词/结果/筛选/错误，回到未激活状态', async () => {
    searchFiles.mockResolvedValue(result());
    search.setQuery('报告');
    search.searchNow();
    await flush();
    search.setTypeFilter('file');
    await flush();
    const seqBefore = search.state.requestSeq;
    search.close();
    expect(search.state.query).toBe('');
    expect(search.state.keyword).toBe('');
    expect(search.state.active).toBe(false);
    expect(search.state.items).toEqual([]);
    expect(search.state.typeFilter).toBe('all');
    expect(search.state.error).toBe('');
    expect(search.state.total).toBe(0);
    expect(search.state.hasMore).toBe(false);
    expect(search.state.loading).toBe(false);
    expect(search.state.requestSeq).toBeGreaterThan(seqBefore);
  });

  it('query 变化但规范化关键词未变时（仅多打尾随空格）不重置旧结果，防抖结束后再刷新', async () => {
    searchFiles.mockResolvedValue(result({ items: [item('a')], total: 1 }));
    search.setQuery('报告');
    search.searchNow();
    await flush();
    expect(search.state.items.map((i) => i.id)).toEqual(['a']);

    searchFiles.mockResolvedValue(result({ items: [item('a'), item('b')], total: 2 }));
    search.setQuery('报告  ');
    expect(search.state.loading).toBe(true);
    expect(search.state.items.map((i) => i.id)).toEqual(['a']);
    await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
    await flush();
    expect(searchFiles).toHaveBeenCalledTimes(2);
    expect(searchFiles.mock.calls[1][0]).toMatchObject({ keyword: '报告', page: 1 });
    expect(search.state.items.map((i) => i.id)).toEqual(['a', 'b']);
  });

  it('loadMore 在未激活/无关键词/加载中时安全忽略', () => {
    search.loadMore();
    search.setQuery('报告');
    search.loadMore();
    expect(searchFiles).not.toHaveBeenCalled();
  });
});
