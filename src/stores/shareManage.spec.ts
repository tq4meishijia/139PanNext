import { beforeEach, describe, expect, it, vi } from 'vitest';
import type {
  CreatedShare,
  RevokeSharesResult,
  ShareLink,
  SharePage,
  ShareTab,
} from '../types/shareManage';

vi.mock('../api/client', () => ({ copyText: vi.fn() }));
vi.mock('../api/shareManage', () => ({
  shareManageApi: { create: vi.fn(), list: vi.fn(), revoke: vi.fn() },
}));

import { copyText } from '../api/client';
import { shareManageApi } from '../api/shareManage';
import { useShareManageStore } from './shareManage';
import { useUiStore } from './ui';

// 全部为合成数据：example.invalid 链接、假提取码。不含任何真实分享信息。
const T0 = new Date(2026, 11, 20, 8, 0).getTime();

function makeLink(id: string, over: Partial<ShareLink> = {}): ShareLink {
  return {
    linkId: id,
    url: `https://example.invalid/s/${id}`,
    passwd: 'DEMO1',
    encrypt: 1,
    pubType: 1,
    name: `合成的分享-${id}`,
    objType: 0,
    owner: '',
    createTime: T0,
    expireTime: T0 + 7 * 86_400_000,
    isInvalid: false,
    status: 'active',
    dlTimes: 0,
    svTimes: 0,
    brwTimes: 0,
    thumb: '',
    ...over,
  };
}

function makePage(
  qryType: ShareTab,
  page: number,
  items: ShareLink[],
  total: number,
  hasMore: boolean,
): SharePage {
  return { qryType, page, pageSize: 20, total, hasMore, items };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

async function flush() {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
}

const ui = useUiStore();
const share = useShareManageStore();

function toastMessages(): string[] {
  return ui.state.toasts.map((t) => t.message);
}

function toastTypes(): string[] {
  return ui.state.toasts.map((t) => t.type);
}

beforeEach(() => {
  vi.clearAllMocks();
  share.resetAll();
  ui.state.toasts.splice(0);
  ui.state.contextMenu.visible = false;
  vi.mocked(shareManageApi.list).mockResolvedValue(makePage(1, 1, [], 0, false));
  vi.mocked(shareManageApi.revoke).mockResolvedValue({ total: 0, succeeded: 0, failed: [], allSucceeded: true });
  vi.mocked(copyText).mockResolvedValue(undefined);
});

describe('shareManage store 列表加载 / 分页 / 切换', () => {
  it('首次加载发出分享：qryType=1、page=1、pageSize=20；保留 total 与 hasMore', async () => {
    const items = [makeLink('a'), makeLink('b')];
    vi.mocked(shareManageApi.list).mockResolvedValue(makePage(1, 1, items, 3, true));

    await share.openView();

    expect(shareManageApi.list).toHaveBeenCalledWith(1, 1, 20);
    const tab = share.state.tabs[1];
    expect(tab.items.map((i) => i.linkId)).toEqual(['a', 'b']);
    expect(tab.page).toBe(1);
    expect(tab.total).toBe(3);
    expect(tab.hasMore).toBe(true);
    expect(tab.loaded).toBe(true);
    expect(tab.loading).toBe(false);
    expect(tab.error).toBe('');
    expect(share.state.activeTab).toBe(1);
  });

  it('加载更多：请求下一页并追加，去重；没有更多后不再请求', async () => {
    vi.mocked(shareManageApi.list)
      .mockResolvedValueOnce(makePage(1, 1, [makeLink('a'), makeLink('b')], 3, true))
      .mockResolvedValueOnce(makePage(1, 2, [makeLink('b'), makeLink('c')], 3, false));
    await share.openView();
    expect(share.state.tabs[1].hasMore).toBe(true);

    await share.loadMore();

    expect(shareManageApi.list).toHaveBeenLastCalledWith(1, 2, 20);
    const tab = share.state.tabs[1];
    expect(tab.items.map((i) => i.linkId)).toEqual(['a', 'b', 'c']);
    expect(tab.page).toBe(2);
    expect(tab.total).toBe(3);
    expect(tab.hasMore).toBe(false);
    expect(tab.loadingMore).toBe(false);

    await share.loadMore();
    expect(shareManageApi.list).toHaveBeenCalledTimes(2);
  });

  it('空列表：loaded=true、items 为空、无错误（视图展示空状态）', async () => {
    vi.mocked(shareManageApi.list).mockResolvedValue(makePage(1, 1, [], 0, false));
    await share.openView();
    const tab = share.state.tabs[1];
    expect(tab.loaded).toBe(true);
    expect(tab.items).toEqual([]);
    expect(tab.total).toBe(0);
    expect(tab.hasMore).toBe(false);
    expect(tab.error).toBe('');
  });

  it('切换“我收到的”首次自动加载 qryType=2；切回已加载的 tab 不重复请求', async () => {
    vi.mocked(shareManageApi.list).mockImplementation(async (qryType) => {
      if (qryType === 2) return makePage(2, 1, [makeLink('r1', { owner: '138****8000' })], 1, false);
      return makePage(1, 1, [makeLink('s1')], 1, false);
    });

    await share.openView();
    share.toggleSelect('s1');
    expect(share.selectedCount.value).toBe(1);

    share.selectTab(2);
    expect(share.state.activeTab).toBe(2);
    expect(share.state.selectedIds).toEqual([]);
    await vi.waitFor(() => expect(share.state.tabs[2].loaded).toBe(true));
    expect(shareManageApi.list).toHaveBeenLastCalledWith(2, 1, 20);
    expect(share.state.tabs[2].items[0].owner).toBe('138****8000');

    const callsBefore = vi.mocked(shareManageApi.list).mock.calls.length;
    share.selectTab(1);
    await flush();
    expect(share.state.activeTab).toBe(1);
    expect(vi.mocked(shareManageApi.list).mock.calls.length).toBe(callsBefore);
  });

  it('重复触发首次加载（loading 中）不会并发请求', async () => {
    const d = deferred<SharePage>();
    vi.mocked(shareManageApi.list).mockReturnValue(d.promise);
    const p1 = share.openView();
    const p2 = share.openView();
    await flush();
    expect(shareManageApi.list).toHaveBeenCalledTimes(1);
    expect(share.state.tabs[1].loading).toBe(true);
    d.resolve(makePage(1, 1, [makeLink('a')], 1, false));
    await Promise.all([p1, p2]);
    expect(share.state.tabs[1].loading).toBe(false);
    expect(share.state.tabs[1].items.length).toBe(1);
  });
});

describe('shareManage store 错误处理', () => {
  it('首次加载失败：记录服务端/IPC 错误文案，不假装空列表', async () => {
    vi.mocked(shareManageApi.list).mockRejectedValue('ERR_AUTH_EXPIRED:登录状态已过期');
    await share.openView();
    const tab = share.state.tabs[1];
    expect(tab.items).toEqual([]);
    expect(tab.loaded).toBe(false);
    expect(tab.error).toBe('登录状态已过期');
    expect(tab.errorScope).toBe('refresh');
    expect(tab.loading).toBe(false);

    // 重试成功后清除错误
    vi.mocked(shareManageApi.list).mockResolvedValue(makePage(1, 1, [makeLink('a')], 1, false));
    await share.refresh();
    expect(tab.error).toBe('');
    expect(tab.errorScope).toBe('');
    expect(tab.items.length).toBe(1);
    expect(tab.loaded).toBe(true);
  });

  it('刷新失败保留旧列表并标记 refresh 错误；成功后替换为新列表', async () => {
    vi.mocked(shareManageApi.list).mockResolvedValueOnce(makePage(1, 1, [makeLink('old')], 1, false));
    await share.openView();

    vi.mocked(shareManageApi.list).mockRejectedValueOnce('ERR_NETWORK:网络不可用');
    await share.refresh();
    let tab = share.state.tabs[1];
    expect(tab.items.map((i) => i.linkId)).toEqual(['old']);
    expect(tab.error).toBe('网络不可用');
    expect(tab.errorScope).toBe('refresh');
    expect(tab.loaded).toBe(true);

    vi.mocked(shareManageApi.list).mockResolvedValueOnce(makePage(1, 1, [makeLink('new')], 1, false));
    await share.refresh();
    tab = share.state.tabs[1];
    expect(tab.error).toBe('');
    expect(tab.errorScope).toBe('');
    expect(tab.items.map((i) => i.linkId)).toEqual(['new']);
  });

  it('“加载更多”失败：保留已加载条目并标记 errorScope=more，重试成功后追加', async () => {
    vi.mocked(shareManageApi.list).mockResolvedValueOnce(makePage(1, 1, [makeLink('a')], 2, true));
    await share.openView();

    vi.mocked(shareManageApi.list).mockRejectedValueOnce('ERR_API:服务端繁忙');
    await share.loadMore();
    const tab = share.state.tabs[1];
    expect(tab.items.map((i) => i.linkId)).toEqual(['a']);
    expect(tab.error).toBe('服务端繁忙');
    expect(tab.errorScope).toBe('more');
    expect(tab.loadingMore).toBe(false);
    expect(tab.hasMore).toBe(true);

    vi.mocked(shareManageApi.list).mockResolvedValueOnce(makePage(1, 2, [makeLink('b')], 2, false));
    await share.loadMore();
    expect(tab.error).toBe('');
    expect(tab.items.map((i) => i.linkId)).toEqual(['a', 'b']);
    expect(tab.hasMore).toBe(false);
  });

  it('刷新可作废进行中的“加载更多”响应，旧响应不会追加到新列表', async () => {
    vi.mocked(shareManageApi.list).mockResolvedValueOnce(makePage(1, 1, [makeLink('a')], 3, true));
    await share.openView();

    const staleMore = deferred<SharePage>();
    vi.mocked(shareManageApi.list).mockReturnValueOnce(staleMore.promise);
    const morePending = share.loadMore();
    await flush();
    expect(share.state.tabs[1].loadingMore).toBe(true);

    // “加载更多”进行中时点击刷新：新请求取代旧请求
    vi.mocked(shareManageApi.list).mockResolvedValueOnce(makePage(1, 1, [makeLink('fresh')], 1, false));
    await share.refresh();
    expect(share.state.tabs[1].items.map((i) => i.linkId)).toEqual(['fresh']);
    expect(share.state.tabs[1].loading).toBe(false);
    expect(share.state.tabs[1].loadingMore).toBe(false);
    expect(share.state.tabs[1].hasMore).toBe(false);

    staleMore.resolve(makePage(1, 2, [makeLink('stale')], 3, true));
    await morePending;
    expect(share.state.tabs[1].items.map((i) => i.linkId)).toEqual(['fresh']);
    expect(share.state.tabs[1].hasMore).toBe(false);
    expect(share.state.tabs[1].page).toBe(1);
  });

  it('resetAll 清空数据并作废 in-flight 加载（退出登录后不残留旧账号分享）', async () => {
    vi.mocked(shareManageApi.list).mockResolvedValueOnce(makePage(1, 1, [makeLink('a')], 1, false));
    await share.openView();
    share.toggleSelect('a');
    expect(share.selectedCount.value).toBe(1);

    const slow = deferred<SharePage>();
    vi.mocked(shareManageApi.list).mockReturnValueOnce(slow.promise);
    const pending = share.refresh();
    await flush();
    share.resetAll();
    slow.resolve(makePage(1, 1, [makeLink('a')], 1, false));
    await pending;
    expect(share.state.tabs[1].items).toEqual([]);
    expect(share.state.tabs[1].loaded).toBe(false);
    expect(share.state.tabs[1].loading).toBe(false);
    expect(share.state.selectedIds).toEqual([]);
    expect(share.state.report).toBeNull();
    expect(share.state.copied).toBeNull();
    expect(share.state.create.open).toBe(false);
    expect(share.state.revoke.open).toBe(false);
  });
});

describe('shareManage store 创建对话框校验与提交', () => {
  it('未选项目 / 仅空白 ID 拒绝打开并提示，不发请求', () => {
    expect(share.openCreate([])).toBe(false);
    expect(share.openCreate([{ id: '  ', name: '空' }])).toBe(false);
    expect(share.state.create.open).toBe(false);
    expect(shareManageApi.create).not.toHaveBeenCalled();
    expect(toastTypes()).toContain('warning');
    expect(toastMessages()).toContain('请先选择要分享的文件或文件夹');
  });

  it('超过 50 项拒绝打开并提示上限', () => {
    const many = Array.from({ length: 51 }, (_, i) => ({ id: `id-${i}`, name: `文件 ${i}` }));
    expect(share.openCreate(many)).toBe(false);
    expect(share.state.create.open).toBe(false);
    expect(toastMessages().some((m) => m.includes('一次最多分享 50 项'))).toBe(true);
    expect(shareManageApi.create).not.toHaveBeenCalled();
  });

  it('打开对话框：去重、去空白、默认 7 天 + 自动生成提取码；再次打开会重置上次结果', () => {
    expect(
      share.openCreate([
        { id: ' a ', name: '工作', isDir: true },
        { id: 'b', name: '报告.pdf' },
        { id: 'a', name: '重复项' },
        { id: '', name: '空 ID' },
      ]),
    ).toBe(true);
    expect(share.state.create.open).toBe(true);
    expect(share.state.create.items).toEqual([
      { id: 'a', name: '工作', isDir: true },
      { id: 'b', name: '报告.pdf', isDir: false },
    ]);
    expect(share.state.create.expires).toBe('7d');
    expect(share.state.create.password).toBe('auto');
    expect(share.state.create.result).toBeNull();
    expect(share.state.create.error).toBe('');
    expect(share.state.create.submitting).toBe(false);
    expect(shareManageApi.create).not.toHaveBeenCalled();
  });

  it('非法有效期枚举不调用 API，并在对话框内报错', async () => {
    share.openCreate([{ id: 'a', name: 'A' }]);
    share.state.create.expires = '30d' as never;
    expect(await share.createShare()).toBe(false);
    expect(share.state.create.error).toContain('有效期');
    expect(share.state.create.submitting).toBe(false);
    expect(share.state.create.result).toBeNull();
    expect(shareManageApi.create).not.toHaveBeenCalled();
  });

  it('非法提取码选项不调用 API，并在对话框内报错', async () => {
    share.openCreate([{ id: 'a', name: 'A' }]);
    share.state.create.password = 'manual' as never;
    expect(await share.createShare()).toBe(false);
    expect(share.state.create.error).toContain('提取码');
    expect(shareManageApi.create).not.toHaveBeenCalled();
  });

  it.each([
    ['7d', 'auto'],
    ['1d', 'auto'],
    ['permanent', 'none'],
    ['7d', 'none'],
  ] as const)('创建成功：expires=%s、password=%s 原样传入 create_share；保存结果并刷新“我发出的”', async (expires, password) => {
    const created: CreatedShare = {
      linkId: 'new-link',
      linkUrl: 'https://example.invalid/s/NEW',
      passwd: password === 'auto' ? 'DEMO9' : '',
      objId: 'obj-1',
      autoFillPasswdLink: '',
    };
    vi.mocked(shareManageApi.create).mockResolvedValue(created);
    vi.mocked(shareManageApi.list).mockResolvedValue(makePage(1, 1, [makeLink('new-link')], 1, false));

    share.openCreate([
      { id: 'a', name: 'A' },
      { id: 'b', name: 'B', isDir: true },
    ]);
    share.state.create.expires = expires;
    share.state.create.password = password;

    const ok = await share.createShare();

    expect(ok).toBe(true);
    expect(shareManageApi.create).toHaveBeenCalledTimes(1);
    expect(shareManageApi.create).toHaveBeenCalledWith({ itemIds: ['a', 'b'], expires, password });
    expect(share.state.create.result).toEqual(created);
    expect(share.state.create.open).toBe(true);
    expect(share.state.create.submitting).toBe(false);
    expect(share.state.create.error).toBe('');
    expect(shareManageApi.list).toHaveBeenCalledWith(1, 1, 20);
    expect(share.state.tabs[1].items.map((i) => i.linkId)).toEqual(['new-link']);
    expect(toastMessages()).toContain('分享已创建');
    expect(toastTypes()).toContain('success');
  });

  it('创建失败：如实显示服务端/网络错误，不产生结果、不刷新列表、保持对话框可重试', async () => {
    vi.mocked(shareManageApi.create).mockRejectedValue('ERR_API:分享失败，名称含敏感词');
    share.openCreate([{ id: 'a', name: 'A' }]);
    const ok = await share.createShare();
    expect(ok).toBe(false);
    expect(share.state.create.result).toBeNull();
    expect(share.state.create.error).toBe('分享失败，名称含敏感词');
    expect(share.state.create.open).toBe(true);
    expect(share.state.create.submitting).toBe(false);
    expect(shareManageApi.list).not.toHaveBeenCalled();
    expect(toastTypes()).not.toContain('success');

    // 重试：同一对话框数据不变
    vi.mocked(shareManageApi.create).mockResolvedValue({
      linkId: 'new-link',
      linkUrl: 'https://example.invalid/s/NEW',
      passwd: 'DEMO9',
      objId: 'obj-1',
      autoFillPasswdLink: '',
    });
    vi.mocked(shareManageApi.list).mockResolvedValue(makePage(1, 1, [makeLink('new-link')], 1, false));
    expect(await share.createShare()).toBe(true);
    expect(share.state.create.error).toBe('');
  });

  it('响应缺少 linkId/linkUrl 时不假装成功，提示到列表确认', async () => {
    vi.mocked(shareManageApi.create).mockResolvedValue({
      linkId: 'new-link',
      linkUrl: '',
      passwd: 'DEMO9',
      objId: '',
      autoFillPasswdLink: '',
    });
    share.openCreate([{ id: 'a', name: 'A' }]);
    expect(await share.createShare()).toBe(false);
    expect(share.state.create.result).toBeNull();
    expect(share.state.create.error).toContain('未返回完整的分享链接');
    expect(toastTypes()).not.toContain('success');
  });

  it('提交中重复点击被忽略、对话框不可关闭；完成后可关闭并重置', async () => {
    const d = deferred<CreatedShare>();
    vi.mocked(shareManageApi.create).mockReturnValue(d.promise);
    share.openCreate([{ id: 'a', name: 'A' }]);
    const pending = share.createShare();
    await flush();
    expect(share.state.create.submitting).toBe(true);
    expect(await share.createShare()).toBe(false);
    share.closeCreate();
    expect(share.state.create.open).toBe(true);

    d.resolve({ linkId: 'l', linkUrl: 'https://example.invalid/s/L', passwd: 'DEMO2', objId: '', autoFillPasswdLink: '' });
    vi.mocked(shareManageApi.list).mockResolvedValue(makePage(1, 1, [], 0, false));
    expect(await pending).toBe(true);
    expect(shareManageApi.create).toHaveBeenCalledTimes(1);
    share.closeCreate();
    expect(share.state.create.open).toBe(false);
    expect(share.state.create.result).toBeNull();
    expect(share.state.create.items).toEqual([]);
  });
});

describe('shareManage store 复制（受控 clipboard）', () => {
  function withCreated(passwd: string) {
    share.openCreate([{ id: 'a', name: 'A' }]);
    share.state.create.result = {
      linkId: 'new-link',
      linkUrl: 'https://example.invalid/s/NEW',
      passwd,
      objId: 'obj-1',
      autoFillPasswdLink: '',
    };
  }

  it('创建结果：复制链接 / 提取码 / 两者，仅调用 copyText 并提示成功', async () => {
    withCreated('DEMO9');
    expect(await share.copyCreated('url')).toBe(true);
    expect(copyText).toHaveBeenLastCalledWith('https://example.invalid/s/NEW');
    expect(share.state.create.copied).toBe('url');

    expect(await share.copyCreated('code')).toBe(true);
    expect(copyText).toHaveBeenLastCalledWith('DEMO9');
    expect(share.state.create.copied).toBe('code');

    expect(await share.copyCreated('both')).toBe(true);
    expect(copyText).toHaveBeenLastCalledWith('链接：https://example.invalid/s/NEW 提取码：DEMO9');
    expect(share.state.create.copied).toBe('both');
    expect(copyText).toHaveBeenCalledTimes(3);
    expect(toastTypes()).toEqual(['success', 'success', 'success']);
  });

  it('创建结果无需提取码：复制提取码不发剪贴板请求并提示；both 仅复制链接', async () => {
    withCreated('');
    expect(await share.copyCreated('code')).toBe(false);
    expect(copyText).not.toHaveBeenCalled();
    expect(share.state.create.copied).toBe('');
    expect(toastMessages()).toContain('此分享无需提取码');

    expect(await share.copyCreated('both')).toBe(true);
    expect(copyText).toHaveBeenLastCalledWith('https://example.invalid/s/NEW');
    expect(share.state.create.copied).toBe('both');
  });

  it('剪贴板写入失败：提示错误、不标记已复制、不泄露链接/提取码到错误文案', async () => {
    withCreated('DEMO9');
    vi.mocked(copyText).mockRejectedValueOnce(new Error('clipboard denied'));
    expect(await share.copyCreated('both')).toBe(false);
    expect(share.state.create.copied).toBe('');
    const last = ui.state.toasts[ui.state.toasts.length - 1];
    expect(last.type).toBe('error');
    expect(last.message).toBe('复制失败：clipboard denied');
    expect(last.message).not.toContain('example.invalid');
    expect(last.message).not.toContain('DEMO9');
  });

  it('列表项复制：链接 / 提取码 / 两者；记录 copied 状态；空链接或缺失提取码不写剪贴板', async () => {
    const link = makeLink('a', { url: 'https://example.invalid/s/a', passwd: 'DEMO5' });
    expect(await share.copyLink(link, 'url')).toBe(true);
    expect(copyText).toHaveBeenLastCalledWith('https://example.invalid/s/a');
    expect(share.state.copied).toEqual({ linkId: 'a', field: 'url' });

    expect(await share.copyLink(link, 'code')).toBe(true);
    expect(copyText).toHaveBeenLastCalledWith('DEMO5');
    expect(share.state.copied).toEqual({ linkId: 'a', field: 'code' });

    expect(await share.copyLink(link, 'both')).toBe(true);
    expect(copyText).toHaveBeenLastCalledWith('链接：https://example.invalid/s/a 提取码：DEMO5');
    expect(share.state.copied).toEqual({ linkId: 'a', field: 'both' });

    const callsBefore = vi.mocked(copyText).mock.calls.length;
    expect(await share.copyLink(makeLink('b', { url: '', passwd: 'DEMO5' }), 'url')).toBe(false);
    expect(await share.copyLink(makeLink('c', { url: 'https://example.invalid/s/c', passwd: '' }), 'code')).toBe(false);
    expect(vi.mocked(copyText).mock.calls.length).toBe(callsBefore);
    expect(share.state.copied).toEqual({ linkId: 'a', field: 'both' });
    expect(toastMessages().some((m) => m.includes('没有可复制的链接'))).toBe(true);
    expect(toastMessages().some((m) => m.includes('未提供提取码'))).toBe(true);
  });

  it('列表项无需提取码时 both 仅复制链接；剪贴板失败不改变 copied 状态', async () => {
    const link = makeLink('a', { url: 'https://example.invalid/s/a', passwd: '' });
    expect(await share.copyLink(link, 'both')).toBe(true);
    expect(copyText).toHaveBeenLastCalledWith('https://example.invalid/s/a');
    expect(share.state.copied).toEqual({ linkId: 'a', field: 'both' });

    vi.mocked(copyText).mockRejectedValueOnce('ERR_CLIPBOARD:not allowed');
    expect(await share.copyLink(makeLink('b'), 'url')).toBe(false);
    expect(share.state.copied).toEqual({ linkId: 'a', field: 'both' });
    expect(toastMessages()).toContain('复制失败：not allowed');
  });

  it('复制过程不向 console 输出链接或提取码', async () => {
    const spies = [
      vi.spyOn(console, 'log').mockImplementation(() => {}),
      vi.spyOn(console, 'info').mockImplementation(() => {}),
      vi.spyOn(console, 'warn').mockImplementation(() => {}),
      vi.spyOn(console, 'error').mockImplementation(() => {}),
    ];
    try {
      withCreated('DEMO9');
      await share.copyCreated('both');
      await share.copyLink(makeLink('a', { passwd: 'DEMO9' }), 'both');
      expect(copyText).toHaveBeenCalledTimes(2);
      for (const spy of spies) expect(spy).not.toHaveBeenCalled();
    } finally {
      for (const spy of spies) spy.mockRestore();
    }
  });
});

describe('shareManage store 选择与取消分享确认', () => {
  async function loadThree() {
    vi.mocked(shareManageApi.list).mockResolvedValue(makePage(1, 1, [makeLink('a'), makeLink('b'), makeLink('c')], 3, false));
    await share.openView();
  }

  it('选择：单选切换、全选当前列表、取消全选；刷新后剔除已不存在的选中项', async () => {
    await loadThree();
    expect(share.selectedCount.value).toBe(0);
    expect(share.allSelected.value).toBe(false);

    share.toggleSelect('a');
    expect(share.state.selectedIds).toEqual(['a']);
    expect(share.selectedCount.value).toBe(1);
    share.toggleSelect('c');
    expect(share.selectedCount.value).toBe(2);
    expect(share.selectedLinks.value.map((l) => l.linkId)).toEqual(['a', 'c']);
    share.toggleSelect('a');
    expect(share.state.selectedIds).toEqual(['c']);

    share.toggleSelectAll();
    expect(share.allSelected.value).toBe(true);
    expect(share.state.selectedIds).toEqual(['a', 'b', 'c']);
    share.toggleSelectAll();
    expect(share.state.selectedIds).toEqual([]);

    share.toggleSelect('b');
    vi.mocked(shareManageApi.list).mockResolvedValue(makePage(1, 1, [makeLink('b'), makeLink('c')], 2, false));
    await share.refresh();
    expect(share.state.selectedIds).toEqual(['b']);
    share.clearSelection();
    expect(share.state.selectedIds).toEqual([]);
  });

  it('收到分享 tab 下不能选择（toggleSelect 无效）', async () => {
    share.selectTab(2);
    await vi.waitFor(() => expect(share.state.tabs[2].loaded).toBe(true));
    share.toggleSelect('a');
    share.selectAllLoaded();
    expect(share.state.selectedIds).toEqual([]);
  });

  it('确认框校验：空选择 / 超过 50 条拒绝打开；去重并回退空名称', () => {
    expect(share.requestRevoke([])).toBe(false);
    expect(toastTypes()).toContain('warning');
    expect(share.state.revoke.open).toBe(false);

    const many = Array.from({ length: 51 }, (_, i) => ({ linkId: `L-${i}`, name: `分享 ${i}` }));
    expect(share.requestRevoke(many)).toBe(false);
    expect(toastMessages().some((m) => m.includes('一次最多取消 50 条'))).toBe(true);
    expect(share.state.revoke.open).toBe(false);

    expect(
      share.requestRevoke([
        { linkId: ' a ', name: '资料' },
        { linkId: 'b', name: '  ' },
        { linkId: 'a', name: '重复' },
        { linkId: '  ', name: '空' },
      ]),
    ).toBe(true);
    expect(share.state.revoke.open).toBe(true);
    expect(share.state.revoke.targets).toEqual([
      { linkId: 'a', name: '资料' },
      { linkId: 'b', name: '未命名分享' },
    ]);
    expect(share.state.revoke.submitting).toBe(false);
    expect(share.state.revoke.error).toBe('');

    // 非提交中可关闭
    share.closeRevoke();
    expect(share.state.revoke.open).toBe(false);
    expect(share.state.revoke.targets).toEqual([]);
  });

  it('全部成功：逐个 linkId 提交，报告成功数，关闭确认框、清空选择、刷新列表并提示成功', async () => {
    await loadThree();
    share.toggleSelect('a');
    share.toggleSelect('b');
    const targets = share.selectedLinks.value.map((l) => ({ linkId: l.linkId, name: l.name }));
    expect(share.requestRevoke(targets)).toBe(true);

    vi.mocked(shareManageApi.revoke).mockResolvedValue({
      total: 2,
      succeeded: 2,
      failed: [],
      allSucceeded: true,
    } satisfies RevokeSharesResult);
    vi.mocked(shareManageApi.list).mockResolvedValue(makePage(1, 1, [makeLink('c')], 1, false));

    await share.confirmRevoke();

    expect(shareManageApi.revoke).toHaveBeenCalledTimes(1);
    expect(shareManageApi.revoke).toHaveBeenCalledWith(['a', 'b']);
    expect(share.state.revoke.open).toBe(false);
    expect(share.state.revoke.submitting).toBe(false);
    expect(share.state.report).toEqual({ total: 2, succeeded: 2, failed: 0, failures: [] });
    expect(share.state.selectedIds).toEqual([]);
    expect(shareManageApi.list).toHaveBeenLastCalledWith(1, 1, 20);
    expect(share.state.tabs[1].items.map((i) => i.linkId)).toEqual(['c']);
    expect(toastTypes()).toEqual(['success']);
    expect(toastMessages()).toEqual(['已取消 2 条分享']);
  });

  it('部分失败：保留成功/失败明细（含名称与原因），刷新列表后失败项仍可见，提示警告而非成功', async () => {
    await loadThree();
    share.toggleSelectAll();
    const targets = share.selectedLinks.value.map((l) => ({ linkId: l.linkId, name: l.name }));
    share.requestRevoke(targets);
    vi.mocked(shareManageApi.revoke).mockResolvedValue({
      total: 3,
      succeeded: 1,
      failed: [
        { linkId: 'b', error: 'ERR_API:无权限取消该分享' },
        { linkId: 'c', error: 'ERR_API:分享不存在' },
      ],
      allSucceeded: false,
    });
    vi.mocked(shareManageApi.list).mockResolvedValue(makePage(1, 1, [makeLink('b'), makeLink('c')], 2, false));

    await share.confirmRevoke();

    expect(share.state.revoke.open).toBe(false);
    expect(share.state.report).toEqual({
      total: 3,
      succeeded: 1,
      failed: 2,
      failures: [
        { linkId: 'b', name: '合成的分享-b', error: '无权限取消该分享' },
        { linkId: 'c', name: '合成的分享-c', error: '分享不存在' },
      ],
    });
    expect(share.state.selectedIds).toEqual([]);
    expect(shareManageApi.list).toHaveBeenLastCalledWith(1, 1, 20);
    expect(share.state.tabs[1].items.map((i) => i.linkId)).toEqual(['b', 'c']);
    expect(toastTypes()).toEqual(['warning']);
    expect(toastMessages()).toEqual(['已取消 1 条分享，2 条取消失败']);
  });

  it('全部失败：报告 succeeded=0、failed=N，提示错误，仍刷新列表以服务端为准', async () => {
    await loadThree();
    share.requestRevoke([{ linkId: 'a', name: '资料' }, { linkId: 'b', name: '' }]);
    vi.mocked(shareManageApi.revoke).mockResolvedValue({
      total: 2,
      succeeded: 0,
      failed: [
        { linkId: 'a', error: 'ERR_API:无权限' },
        { linkId: 'b', error: 'ERR_API:服务端返回未成功' },
      ],
      allSucceeded: false,
    });

    await share.confirmRevoke();

    expect(share.state.revoke.open).toBe(false);
    expect(share.state.report?.succeeded).toBe(0);
    expect(share.state.report?.failed).toBe(2);
    expect(share.state.report?.failures).toEqual([
      { linkId: 'a', name: '资料', error: '无权限' },
      { linkId: 'b', name: '未命名分享', error: '服务端返回未成功' },
    ]);
    expect(shareManageApi.list).toHaveBeenLastCalledWith(1, 1, 20);
    expect(toastTypes()).toEqual(['error']);
    expect(toastMessages()).toEqual(['取消分享失败（2 条）']);
  });

  it('请求级失败（网络 / 未登录等）：确认框保持打开并显示错误，可重试；不刷新列表', async () => {
    await loadThree();
    const listCalls = vi.mocked(shareManageApi.list).mock.calls.length;
    share.requestRevoke([{ linkId: 'a', name: '资料' }]);
    vi.mocked(shareManageApi.revoke).mockRejectedValueOnce('ERR_AUTH:取消分享需要先登录');

    await share.confirmRevoke();
    expect(share.state.revoke.open).toBe(true);
    expect(share.state.revoke.submitting).toBe(false);
    expect(share.state.revoke.error).toBe('取消分享需要先登录');
    expect(share.state.revoke.targets).toEqual([{ linkId: 'a', name: '资料' }]);
    expect(share.state.report).toBeNull();
    expect(vi.mocked(shareManageApi.list).mock.calls.length).toBe(listCalls);
    expect(toastTypes()).toEqual(['error']);
    expect(toastMessages()).toEqual(['取消分享失败：取消分享需要先登录']);

    // 提交中重复确认、关闭均被忽略
    const d = deferred<RevokeSharesResult>();
    vi.mocked(shareManageApi.revoke).mockReturnValueOnce(d.promise);
    const pending = share.confirmRevoke();
    await flush();
    expect(share.state.revoke.submitting).toBe(true);
    share.closeRevoke();
    expect(share.state.revoke.open).toBe(true);
    await share.confirmRevoke();
    expect(shareManageApi.revoke).toHaveBeenCalledTimes(2);
    vi.mocked(shareManageApi.list).mockResolvedValue(makePage(1, 1, [makeLink('b'), makeLink('c')], 2, false));
    d.resolve({ total: 1, succeeded: 1, failed: [], allSucceeded: true });
    await pending;
    expect(share.state.revoke.open).toBe(false);
    expect(share.state.revoke.error).toBe('');
    expect(share.state.report).toEqual({ total: 1, succeeded: 1, failed: 0, failures: [] });
  });

  it('支持重试失败项所需的失败明细；dismissReport 仅清除报告', async () => {
    await loadThree();
    share.requestRevoke([{ linkId: 'a', name: '资料' }, { linkId: 'b', name: '报告' }]);
    vi.mocked(shareManageApi.revoke).mockResolvedValue({
      total: 2,
      succeeded: 0,
      failed: [{ linkId: 'a', error: 'ERR_API:稍后再试' }],
      allSucceeded: false,
    });
    await share.confirmRevoke();
    expect(share.state.report).not.toBeNull();
    expect(share.state.report?.failures[0]).toEqual({ linkId: 'a', name: '资料', error: '稍后再试' });

    share.dismissReport();
    expect(share.state.report).toBeNull();
    // 重试只带失败项
    share.requestRevoke([{ linkId: 'a', name: '资料' }]);
    vi.mocked(shareManageApi.revoke).mockResolvedValue({ total: 1, succeeded: 1, failed: [], allSucceeded: true });
    await share.confirmRevoke();
    expect(shareManageApi.revoke).toHaveBeenLastCalledWith(['a']);
    expect(share.state.report).toEqual({ total: 1, succeeded: 1, failed: 0, failures: [] });
  });
});
