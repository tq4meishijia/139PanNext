import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { createSSRApp } from 'vue';
import { renderToString } from '@vue/server-renderer';
import type { SearchFileItem } from '../../types/api';
import { useSearchStore } from '../../stores/search';
import { SEARCH_PAGE_SIZE } from '../../utils/search';
import SearchResultsPanel from './SearchResultsPanel.vue';

function item(id: string, over: Partial<SearchFileItem> = {}): SearchFileItem {
  return {
    id,
    name: `${id}.txt`,
    isDir: false,
    type: '1',
    category: 'file',
    parentFileId: 'd1',
    namePath: `/照片/${id}.txt`,
    idPath: `/d1/${id}`,
    size: 2048,
    updated: '2026-12-01 10:00:00',
    ...over,
  };
}

async function renderPanel(): Promise<string> {
  return renderToString(createSSRApp(SearchResultsPanel));
}

function count(html: string, needle: string): number {
  return html.split(needle).length - 1;
}

describe('F05 SearchResultsPanel 渲染', () => {
  const search = useSearchStore();

  beforeEach(() => {
    search.close();
    Object.assign(search.state, {
      query: '报告',
      keyword: '报告',
      active: true,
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
  });

  it('首次加载中：显示加载态而不是空结果', async () => {
    search.state.loading = true;
    search.state.searched = false;
    const html = await renderPanel();
    expect(html).toContain('data-testid="search-loading"');
    expect(html).toContain('正在搜索「报告」');
    expect(html).not.toContain('data-testid="search-empty"');
    expect(html).not.toContain('data-testid="search-error"');
    expect(html).not.toContain('data-testid="search-result-row"');
  });

  it('结果列表：显示名称/类型/路径/大小，文件夹与文件动作不同，含总数与加载更多', async () => {
    Object.assign(search.state, {
      searched: true,
      total: 3,
      totalExact: true,
      hasMore: true,
      page: 1,
      items: [
        item('d1', { name: '照片', isDir: true, type: '2', category: 'folder', namePath: '/照片' }),
        item('f1', { name: '报告.pdf', namePath: '/照片/报告.pdf', size: 2048 }),
      ],
    });
    const html = await renderPanel();
    expect(count(html, 'data-testid="search-result-row"')).toBe(2);
    expect(html).toContain('照片');
    expect(html).toContain('报告.pdf');
    expect(html).toContain('文件夹');
    expect(html).toContain('文件');
    expect(html).toContain('/照片/报告.pdf');
    expect(html).toContain('共 3 条');
    expect(html).toContain('已显示 2 条');
    expect(html).toContain('data-testid="search-load-more-btn"');
    // 文件夹只有「打开」按钮；文件有下载 + 复制直链按钮
    expect(count(html, 'data-testid="search-open-dir-btn"')).toBe(1);
    expect(count(html, 'data-testid="search-download-btn"')).toBe(1);
    expect(count(html, 'data-testid="search-link-btn"')).toBe(1);
    // 文件夹按自身 id 打开，文件按 parentFileId 定位
    expect(html).toContain('data-testid="search-results-panel"');
    expect(html).not.toContain('data-testid="search-empty"');
    expect(html).not.toContain('data-testid="search-loading"');
  });

  it('全部加载完：显示「已加载全部」且无加载更多按钮；total 不精确时显示约数与说明', async () => {
    Object.assign(search.state, {
      searched: true,
      total: 1,
      totalExact: false,
      hasMore: false,
      page: 1,
      items: [item('f1')],
    });
    const html = await renderPanel();
    expect(html).toContain('data-testid="search-end"');
    expect(html).not.toContain('data-testid="search-load-more-btn"');
    expect(html).toContain('约 1 条');
    expect(html).toContain('服务端未返回总数');
  });

  it('空结果：显示空态文案与关闭按钮，不带重试/加载更多', async () => {
    Object.assign(search.state, { searched: true, total: 0, items: [] });
    const html = await renderPanel();
    expect(html).toContain('data-testid="search-empty"');
    expect(html).toContain('未找到与「报告」匹配的文件');
    expect(html).toContain('关闭搜索');
    expect(html).not.toContain('data-testid="search-retry-btn"');
    expect(html).not.toContain('data-testid="search-load-more-btn"');
    expect(html).not.toContain('data-testid="search-result-row"');
  });

  it('首次加载失败：展示脱敏错误与重试/返回按钮', async () => {
    Object.assign(search.state, {
      searched: true,
      error: '当前未登录，请先登录后再搜索',
      errorCode: 'ERR_AUTH',
      items: [],
    });
    const html = await renderPanel();
    expect(html).toContain('data-testid="search-error"');
    expect(html).toContain('当前未登录，请先登录后再搜索');
    expect(html).toContain('data-testid="search-retry-btn"');
    expect(html).toContain('返回目录');
    expect(html).not.toContain('data-testid="search-loading"');
  });

  it('类型筛选：高亮当前项并显示提示；当前页筛选为空但 hasMore 时给出「加载更多」「查看全部类型」', async () => {
    Object.assign(search.state, {
      searched: true,
      typeFilter: 'folder',
      items: [],
      total: 5,
      totalExact: true,
      hasMore: true,
    });
    const html = await renderPanel();
    expect(html).toContain('data-testid="search-filter-hint"');
    expect(html).toContain('类型筛选仅作用于每页已加载的结果');
    expect(html).toContain('data-testid="search-filter-folder"');
    expect(html).toContain('aria-pressed="true"');
    expect(html).toContain('data-testid="search-empty"');
    expect(html).toContain('当前页没有符合「仅文件夹」的结果');
    expect(html).toContain('data-testid="search-empty-load-more-btn"');
    expect(html).toContain('data-testid="search-reset-filter-btn"');
    // 空态 + 有更多：不展示结果列表
    expect(html).not.toContain('data-testid="search-result-row"');
    // 空态 footer 被 v-else 隐藏，加载更多在空态操作区
    expect(html).not.toContain('data-testid="search-load-more-btn"');
  });

  it('筛选后为空且无更多：不出现加载更多，只提示切换全部或换关键词', async () => {
    Object.assign(search.state, {
      searched: true,
      typeFilter: 'file',
      items: [],
      total: 1,
      totalExact: true,
      hasMore: false,
    });
    const html = await renderPanel();
    expect(html).toContain('当前页没有符合「仅文件」的结果');
    expect(html).not.toContain('data-testid="search-empty-load-more-btn"');
    expect(html).toContain('data-testid="search-reset-filter-btn"');
  });

  it('追加加载失败：已加载条目保留，显示内联错误条（重试）与加载更多按钮，不覆盖为空态', async () => {
    Object.assign(search.state, {
      searched: true,
      page: 1,
      items: [item('a')],
      total: 2,
      totalExact: true,
      hasMore: true,
      error: '网络连接失败',
      errorCode: 'ERR_NETWORK',
      appendFailed: true,
    });
    const html = await renderPanel();
    expect(count(html, 'data-testid="search-result-row"')).toBe(1);
    expect(html).toContain('data-testid="search-append-error"');
    expect(html).toContain('网络连接失败');
    expect(html).toContain('data-testid="search-append-retry-btn"');
    expect(html).toContain('data-testid="search-load-more-btn"');
    expect(html).not.toContain('data-testid="search-error"');
    expect(html).not.toContain('data-testid="search-empty"');
  });

  it('正在加载更多：显示底部加载指示并禁用重复加载', async () => {
    Object.assign(search.state, {
      searched: true,
      page: 1,
      items: [item('a')],
      total: 2,
      totalExact: true,
      hasMore: true,
      loadingMore: true,
    });
    const html = await renderPanel();
    expect(html).toContain('data-testid="search-loading-more"');
    expect(html).toContain('正在加载更多');
    expect(html).toContain('加载中…');
    expect(html).toMatch(/data-testid="search-load-more-btn"[^>]*disabled/);
  });

  it('类型筛选存在时摘要补充筛选说明；多页时显示页码', async () => {
    Object.assign(search.state, {
      searched: true,
      page: 2,
      typeFilter: 'folder',
      total: 6,
      totalExact: true,
      hasMore: false,
      items: [item('d2', { name: '相册', isDir: true, type: '2' })],
    });
    const html = await renderPanel();
    expect(html).toContain('已按「仅文件夹」筛选');
    expect(html).toContain('第 2 页');
    expect(html).toContain('已显示 1 条');
  });

  it('文件名与关键词中的 HTML 被转义（不注入标记）', async () => {
    Object.assign(search.state, {
      keyword: '<b>报告</b>',
      query: '<b>报告</b>',
      searched: true,
      total: 1,
      totalExact: true,
      items: [item('x', { name: '<img src=x onerror=alert(1)>', namePath: '/<script>/a.txt' })],
    });
    const html = await renderPanel();
    expect(html).toContain('&lt;img src=x onerror=alert(1)&gt;');
    expect(html).toContain('&lt;b&gt;报告&lt;/b&gt;');
    expect(html).not.toContain('<img src=x');
    expect(html).not.toContain('<script>/a.txt');
    expect(html).not.toContain('<b>报告</b>');
  });

  it('没有路径信息但有 parentFileId 的文件：路径列显示推导位置而不为空', async () => {
    Object.assign(search.state, {
      searched: true,
      total: 1,
      totalExact: true,
      items: [item('f9', { name: '神秘.bin', namePath: '', idPath: '', parentFileId: 'd7' })],
    });
    const html = await renderPanel();
    expect(html).toContain('神秘.bin');
    expect(html).toContain('所在目录');
  });
});
