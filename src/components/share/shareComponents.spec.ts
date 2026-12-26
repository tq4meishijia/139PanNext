import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createSSRApp, h, type Component } from 'vue';
import { renderToString } from 'vue/server-renderer';
import type { AppStatus } from '../../types/api';
import type { ShareLink, SharePage, ShareTab } from '../../types/shareManage';

// BaseModal 的真实实现只在浏览器事件/焦点逻辑上依赖 document，SSR 测试用轻量替身保留开合与插槽结构。
vi.mock('../modals/BaseModal.vue', async () => {
  const { defineComponent } = await import('vue');
  return {
    default: defineComponent({
      name: 'BaseModalStub',
      props: {
        open: { type: Boolean, default: false },
        title: { type: String, default: '' },
        subtitle: { type: String, default: '' },
        width: { type: Number, default: 480 },
        closeOnBackdrop: { type: Boolean, default: true },
        closeDisabled: { type: Boolean, default: false },
        closeLabel: { type: String, default: '' },
      },
      emits: ['close'],
      setup(props, { slots, attrs }) {
        return () =>
          props.open
            ? h('div', { class: 'modal-stub', ...attrs }, [
                h('h2', { class: 'modal-stub-title' }, props.title),
                props.subtitle ? h('p', { class: 'modal-stub-subtitle' }, props.subtitle) : null,
                h('div', { class: 'modal-body' }, slots.default?.()),
                slots.footer ? h('div', { class: 'modal-footer' }, slots.footer()) : null,
              ])
            : null;
      },
    }),
  };
});

vi.mock('../../api/shareManage', () => ({
  shareManageApi: { create: vi.fn(), list: vi.fn(), revoke: vi.fn() },
}));
vi.mock('../../api/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../../api/client')>();
  return { ...actual, copyText: vi.fn() };
});

import { shareManageApi } from '../../api/shareManage';
import { useAuthStore } from '../../stores/auth';
import { useShareManageStore } from '../../stores/shareManage';
import CreateShareDialog from './CreateShareDialog.vue';
import RevokeShareDialog from './RevokeShareDialog.vue';
import ShareManageView from './ShareManageView.vue';

// 仅合成数据：example.invalid 链接与假提取码，不含任何真实分享信息。
const NOW = Date.now();

function makeLink(id: string, over: Partial<ShareLink> = {}): ShareLink {
  return {
    linkId: id,
    url: `https://example.invalid/s/${id}`,
    passwd: 'DMO5X',
    encrypt: 1,
    pubType: 1,
    name: `资料-${id}`,
    objType: 0,
    owner: '',
    createTime: new Date(2026, 11, 20, 8, 0).getTime(),
    expireTime: NOW + 7 * 86_400_000,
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

async function render(component: Component): Promise<string> {
  const app = createSSRApp({ render: () => h(component) });
  return await renderToString(app);
}

const auth = useAuthStore();
const share = useShareManageStore();

function setLoggedIn(loggedIn: boolean): void {
  auth.state.status = { loggedIn } as unknown as AppStatus;
}

beforeEach(() => {
  vi.clearAllMocks();
  share.resetAll();
  setLoggedIn(true);
  vi.mocked(shareManageApi.list).mockResolvedValue(makePage(1, 1, [], 0, false));
  vi.mocked(shareManageApi.revoke).mockResolvedValue({ total: 0, succeeded: 0, failed: [], allSucceeded: true });
});

afterEach(() => {
  auth.state.status = null;
  share.resetAll();
});

describe('CreateShareDialog 渲染（SSR）', () => {
  it('关闭时不渲染内容；打开时显示目标预览、有效期与提取码选项及操作按钮', async () => {
    expect(await render(CreateShareDialog)).toBe('<!---->');

    share.openCreate([
      { id: 'a', name: '项目资料', isDir: true },
      { id: 'b', name: '说明.pdf' },
    ]);
    const html = await render(CreateShareDialog);
    expect(html).toContain('data-testid="create-share-dialog"');
    expect(html).toContain('创建分享链接');
    expect(html).toContain('将 2 个文件或文件夹生成一个分享链接');
    expect(html).toContain('项目资料');
    expect(html).toContain('说明.pdf');
    expect(html).toContain('将分享以下 2 项');
    for (const value of ['7d', '1d', 'permanent']) {
      expect(html).toContain(`data-testid="share-expires-${value}"`);
    }
    for (const value of ['auto', 'none']) {
      expect(html).toContain(`data-testid="share-password-${value}"`);
    }
    expect(html).toContain('data-testid="create-share-submit"');
    expect(html).toContain('data-testid="create-share-cancel"');
    expect(html).not.toContain('data-testid="create-share-result"');
    // 初始未提交：无错误、非 loading
    expect(html).not.toContain('data-testid="create-share-error"');
    expect(html).not.toContain('data-loading="true"');
  });

  it('默认选中 7 天与自动生成提取码；目标超过 5 项时折叠为数量提示', () => {
    const items = Array.from({ length: 7 }, (_, i) => ({ id: `i${i}`, name: `文件-${i}` }));
    share.openCreate(items);
    return render(CreateShareDialog).then((html) => {
      expect(html).toContain('… 以及另外 2 项');
      expect(html).not.toContain('文件-5');
      expect(html).toMatch(/data-testid="share-expires-7d"[\s\S]*?<input[^>]*checked/);
      expect(html).toMatch(/data-testid="share-password-auto"[\s\S]*?<input[^>]*checked/);
    });
  });

  it('枚举校验失败后渲染错误文案且不出现成功结果', async () => {
    share.openCreate([{ id: 'a', name: 'A' }]);
    share.state.create.expires = '30d' as never;
    await share.createShare();
    const html = await render(CreateShareDialog);
    expect(shareManageApi.create).not.toHaveBeenCalled();
    expect(html).toContain('data-testid="create-share-error"');
    expect(html).toContain('请选择有效的有效期选项');
    expect(html).not.toContain('data-testid="create-share-result"');
    expect(html).not.toContain('分享已创建');
  });

  it('提交中：按钮 disabled + loading 标识，文案变为正在创建', async () => {
    share.openCreate([{ id: 'a', name: 'A' }]);
    share.state.create.submitting = true;
    const html = await render(CreateShareDialog);
    expect(html).toContain('正在创建…');
    expect(html).toMatch(/data-testid="create-share-submit"[^>]*disabled/);
    expect(html).toContain('data-loading="true"');
  });

  it('创建成功后渲染只读链接、提取码及复制按钮；关闭即不再渲染敏感值', async () => {
    vi.mocked(shareManageApi.create).mockResolvedValue({
      linkId: 'new-link',
      linkUrl: 'https://example.invalid/s/NEW-LINK',
      passwd: 'DMO9X',
      objId: 'obj-1',
      autoFillPasswdLink: '',
    });
    share.openCreate([{ id: 'a', name: 'A' }]);
    await share.createShare();
    const html = await render(CreateShareDialog);
    expect(html).toContain('分享已创建');
    expect(html).toContain('data-testid="create-share-result"');
    expect(html).toContain('data-testid="created-share-url"');
    expect(html).toContain('value="https://example.invalid/s/NEW-LINK"');
    expect(html).toContain('data-testid="created-share-code"');
    expect(html).toContain('value="DMO9X"');
    expect(html).toContain('data-testid="created-copy-url"');
    expect(html).toContain('data-testid="created-copy-code"');
    expect(html).toContain('data-testid="created-copy-both"');
    expect(html).toContain('data-testid="create-share-done"');
    // 表单与提交按钮不再出现
    expect(html).not.toContain('data-testid="create-share-submit"');
    expect(html).not.toContain('data-testid="create-share-error"');
    // 复制成功后按钮文案切换为“已复制”
    await share.copyCreated('url');
    const htmlCopied = await render(CreateShareDialog);
    expect(htmlCopied).toMatch(/data-testid="created-copy-url"[^>]*>\s*(?:<svg[\s\S]*?<\/svg>)?\s*<span[^>]*>已复制<\/span>/);

    share.closeCreate();
    expect(await render(CreateShareDialog)).toBe('<!---->');
  });

  it('无提取码的创建结果：不渲染提取码输入框与“复制链接及提取码”按钮', async () => {
    vi.mocked(shareManageApi.create).mockResolvedValue({
      linkId: 'new-link',
      linkUrl: 'https://example.invalid/s/NEW-LINK',
      passwd: '',
      objId: 'obj-1',
      autoFillPasswdLink: '',
    });
    share.openCreate([{ id: 'a', name: 'A' }]);
    share.state.create.password = 'none';
    await share.createShare();
    const html = await render(CreateShareDialog);
    expect(html).toContain('data-testid="created-share-url"');
    expect(html).toContain('data-testid="created-share-no-code"');
    expect(html).toContain('此分享无需提取码');
    expect(html).not.toContain('data-testid="created-share-code"');
    expect(html).not.toContain('data-testid="created-copy-code"');
    expect(html).not.toContain('data-testid="created-copy-both"');
    expect(html).not.toContain('分享提取码');
  });

  it('创建失败：渲染服务端错误文案，不出现成功结果', async () => {
    vi.mocked(shareManageApi.create).mockRejectedValue('ERR_API:分享失败，名称含敏感词');
    share.openCreate([{ id: 'a', name: 'A' }]);
    await share.createShare();
    const html = await render(CreateShareDialog);
    expect(html).toContain('data-testid="create-share-error"');
    expect(html).toContain('分享失败，名称含敏感词');
    expect(html).not.toContain('ERR_API:');
    expect(html).not.toContain('data-testid="create-share-result"');
    expect(html).toMatch(/data-testid="create-share-submit"[^>]*>/);
    expect(html).not.toMatch(/data-testid="create-share-submit"[^>]*disabled/);
  });
});

describe('RevokeShareDialog 渲染（SSR）', () => {
  it('确认框展示将取消的分享名称、数量与警示；未确认时不发请求', async () => {
    share.requestRevoke([
      { linkId: 'a', name: '资料-A' },
      { linkId: 'b', name: '资料-B' },
    ]);
    const html = await render(RevokeShareDialog);
    expect(shareManageApi.revoke).not.toHaveBeenCalled();
    expect(html).toContain('data-testid="revoke-share-dialog"');
    expect(html).toContain('取消 2 条分享？');
    expect(html).toContain('取消后原分享链接将立即失效，且无法恢复');
    expect(html).toContain('资料-A');
    expect(html).toContain('资料-B');
    expect(html).toContain('确认取消（2 条）');
    expect(html).toContain('data-testid="revoke-cancel"');
    expect(html).toContain('data-testid="revoke-confirm"');
    expect(html).toContain('data-autofocus');
    expect(html).not.toContain('data-testid="revoke-share-error"');
    expect(html).not.toContain('data-loading="true"');
  });

  it('单条取消显示单数标题、按钮文案与更多条目折叠', async () => {
    share.requestRevoke([{ linkId: 'a', name: '唯一分享' }]);
    let html = await render(RevokeShareDialog);
    expect(html).toContain('取消这条分享？');
    expect(html).toContain('确认取消分享');
    expect(html).not.toContain('确认取消（1 条）');

    const many = Array.from({ length: 7 }, (_, i) => ({ linkId: `l${i}`, name: `分享-${i}` }));
    share.requestRevoke(many);
    html = await render(RevokeShareDialog);
    expect(html).toContain('取消 7 条分享？');
    expect(html).toContain('… 以及另外 2 条分享');
    expect(html).not.toContain('分享-5');
  });

  it('确认取消中：按钮 disabled + loading，文案变为正在取消', async () => {
    share.requestRevoke([{ linkId: 'a', name: 'A' }]);
    share.state.revoke.submitting = true;
    const html = await render(RevokeShareDialog);
    expect(html).toContain('正在取消…');
    expect(html).toMatch(/data-testid="revoke-confirm"[^>]*disabled/);
    expect(html).toContain('data-loading="true"');
    expect(html).toMatch(/data-testid="revoke-cancel"[^>]*disabled/);
  });

  it('请求级失败后确认框保持打开并显示错误（已去掉 ERR_ 前缀）', async () => {
    vi.mocked(shareManageApi.revoke).mockRejectedValue('ERR_AUTH:取消分享需要先登录');
    share.requestRevoke([{ linkId: 'a', name: 'A' }]);
    await share.confirmRevoke();
    const html = await render(RevokeShareDialog);
    expect(html).toContain('data-testid="revoke-share-dialog"');
    expect(html).toContain('data-testid="revoke-share-error"');
    expect(html).toContain('取消分享需要先登录');
    expect(html).not.toContain('ERR_AUTH:');
    expect(html).toContain('确认取消分享');
  });
});

describe('ShareManageView 渲染（SSR）', () => {
  it('未登录：只显示登录引导，不请求列表、不渲染分享数据', async () => {
    setLoggedIn(false);
    const html = await render(ShareManageView);
    expect(shareManageApi.list).not.toHaveBeenCalled();
    expect(html).toContain('我的分享');
    expect(html).toContain('登录后管理你的分享');
    expect(html).toContain('登录账号');
    expect(html).toContain('data-testid="share-refresh-btn"');
    expect(html).not.toContain('data-testid="share-list"');
    expect(html).not.toContain('data-testid="share-tab-sent"');
    expect(html).not.toContain('data-testid="share-item"');
    expect(html).not.toContain('data-testid="share-copy-link"');
    expect(html).not.toContain('data-testid="share-revoke-selected"');
  });

  it('初始加载中：显示加载提示，不提前显示空状态', async () => {
    const html = await render(ShareManageView);
    expect(html).toContain('data-testid="share-loading"');
    expect(html).toContain('正在加载我发出的分享');
    expect(html).not.toContain('还没有发出过分享');
    expect(html).not.toContain('分享列表加载失败');
  });

  it('列表：展示名称、有效/已过期/已失效、创建时间、有效期与提取码存在标记；HTML 不含链接与提取码明文', async () => {
    const items = [
      makeLink('a', { name: '有效资料', passwd: 'DMO5A' }),
      makeLink('b', { name: '过期资料', passwd: '', expireTime: NOW - 1000 }),
      makeLink('c', { name: '失效资料', passwd: '', expireTime: 0, isInvalid: true, status: 'expired' }),
    ];
    vi.mocked(shareManageApi.list).mockResolvedValue(makePage(1, 1, items, 5, true));
    await share.openView();

    const html = await render(ShareManageView);
    expect(html).toContain('data-testid="share-list"');
    expect(html.match(/data-testid="share-item"/g)?.length).toBe(3);
    expect(html).toContain('有效资料');
    expect(html).toContain('过期资料');
    expect(html).toContain('失效资料');
    expect(html).toContain('>有效<');
    expect(html).toContain('>已过期<');
    expect(html).toContain('>已失效<');
    expect(html).toContain('data-status="active"');
    expect(html).toContain('data-status="expired"');
    expect(html).toContain('data-status="invalid"');
    expect(html).toContain('创建于 2026-12-20 08:00');
    expect(html).toContain('永久有效');
    expect(html).toContain('有效期至 ');
    expect(html).toContain('需提取码');
    expect(html).toContain('无需提取码');
    // 仅显示状态徽标，不将服务端返回的 url / passwd 渲染进列表 HTML
    for (const it of items) {
      expect(html).not.toContain(it.url);
      if (it.passwd) expect(html).not.toContain(it.passwd);
    }
    expect(html).not.toContain('example.invalid');
    // 链接存在的项可复制：3 项都有 url → 3 个复制链接按钮；仅 a 有提取码 → 1 个复制提取码、1 个复制两者
    expect(html.match(/data-testid="share-copy-link"/g)?.length).toBe(3);
    expect(html.match(/data-testid="share-copy-code"/g)?.length).toBe(1);
    expect(html.match(/data-testid="share-copy-both"/g)?.length).toBe(1);
    expect(html.match(/data-testid="share-revoke-btn"/g)?.length).toBe(3);
    // 分页信息与“加载更多”
    expect(html).toContain('已显示 3 条，共 5 条');
    expect(html).toContain('data-testid="share-load-more"');
    // 我发出的 tab：复选框 + 取消操作；收到的提示不应出现
    expect(html.match(/data-testid="share-select-checkbox"/g)?.length).toBe(3);
    expect(html).not.toContain('分享人：');
  });

  it('没有更多时隐藏“加载更多”，全选后复选框与数量同步', async () => {
    vi.mocked(shareManageApi.list).mockResolvedValue(makePage(1, 1, [makeLink('a'), makeLink('b')], 2, false));
    await share.openView();
    share.toggleSelect('a');
    let html = await render(ShareManageView);
    expect(html).not.toContain('data-testid="share-load-more"');
    expect(html).toContain('已加载全部');
    expect(html).toMatch(/已选 <strong class="num"[^>]*>1<\/strong> 条/);
    expect(html).not.toContain('取消全选');
    expect(html).toContain('全选当前列表');
    // 仅 a 被勾选
    expect(html).toMatch(/data-testid="share-select-checkbox"/);
    expect(html.match(/checked/g)?.length).toBe(1);

    share.toggleSelectAll();
    html = await render(ShareManageView);
    expect(html.match(/checked/g)?.length).toBe(2);
    expect(html).toContain('取消全选');
    expect(html).toMatch(/已选 <strong class="num"[^>]*>2<\/strong> 条/);
  });

  it('复制成功后对应按钮文案变为“已复制”', async () => {
    vi.mocked(shareManageApi.list).mockResolvedValue(makePage(1, 1, [makeLink('a')], 1, false));
    await share.openView();
    await share.copyLink(share.state.tabs[1].items[0], 'url');
    const html = await render(ShareManageView);
    expect(html).toMatch(/data-testid="share-copy-link"[^>]*>\s*(?:<svg[\s\S]*?<\/svg>)?\s*<span[^>]*>已复制<\/span>/);
    expect(html).toMatch(/data-testid="share-copy-code"[^>]*>\s*(?:<svg[\s\S]*?<\/svg>)?\s*<span[^>]*>复制提取码<\/span>/);
  });

  it('首次加载失败：显示错误状态与真实错误文案，不显示空状态', async () => {
    vi.mocked(shareManageApi.list).mockRejectedValue('ERR_NETWORK:网络不可用');
    await share.openView();
    const html = await render(ShareManageView);
    expect(html).toContain('分享列表加载失败');
    expect(html).toContain('网络不可用');
    expect(html).toContain('重新加载');
    expect(html).not.toContain('还没有发出过分享');
    expect(html).not.toContain('data-testid="share-loading"');
  });

  it('空状态：发出与收到分别提示，并给出正确的下一步入口', async () => {
    await share.openView();
    let html = await render(ShareManageView);
    expect(html).toContain('还没有发出过分享');
    expect(html).toContain('去我的文件');
    expect(html).not.toContain('data-testid="share-list"');

    share.selectTab(2);
    await vi.waitFor(() => expect(share.state.tabs[2].loaded).toBe(true));
    html = await render(ShareManageView);
    expect(html).toContain('还没有收到分享');
    expect(html).not.toContain('还没有发出过分享');
    expect(html).not.toContain('data-testid="share-list"');
  });

  it('我收到的 tab：带分享人、提示去分享链接打开，仅可复制不可取消或勾选', async () => {
    vi.mocked(shareManageApi.list).mockImplementation(async (qryType) => {
      if (qryType === 2) {
        return makePage(2, 1, [makeLink('r1', { name: '收到的资料', passwd: '', owner: '138****8000' })], 1, false);
      }
      return makePage(1, 1, [], 0, false);
    });
    await share.openView();
    share.selectTab(2);
    await vi.waitFor(() => expect(share.state.tabs[2].loaded).toBe(true));
    const html = await render(ShareManageView);
    expect(html).toContain('收到的资料');
    expect(html).toContain('分享人：138****8000');
    expect(html).toContain('收到的分享仅展示状态与复制操作');
    expect(html).toContain('data-testid="share-copy-link"');
    expect(html).toContain('无需提取码');
    expect(html).not.toContain('data-testid="share-revoke-btn"');
    expect(html).not.toContain('data-testid="share-select-checkbox"');
    expect(html).not.toContain('data-testid="share-revoke-selected"');
    expect(html).not.toContain('data-testid="share-select-all"');
    expect(html).not.toContain('example.invalid');
    expect(html).not.toContain('data-testid="share-copy-code"');
    expect(html).not.toContain('复制链接及提取码');
    // 收到 tab 的 active 高亮与计数
    expect(html).toContain('data-testid="share-tab-received"');
    expect(html).toMatch(/class="filter-active filter-seg"[^>]*data-testid="share-tab-received"/);
  });

  it('刷新失败但已有列表：保留卡片并显示行内错误与重新加载入口，不覆盖为空状态', async () => {
    vi.mocked(shareManageApi.list).mockResolvedValueOnce(makePage(1, 1, [makeLink('a', { name: '保留的资料' })], 1, false));
    await share.openView();
    vi.mocked(shareManageApi.list).mockRejectedValueOnce('ERR_API:服务端繁忙');
    await share.refresh();
    const html = await render(ShareManageView);
    expect(html).toContain('data-testid="share-inline-error"');
    expect(html).toContain('刷新失败（已保留当前列表）：服务端繁忙');
    expect(html).toContain('重新加载');
    expect(html).toContain('保留的资料');
    expect(html).toContain('data-testid="share-list"');
    expect(html).not.toContain('分享列表加载失败');
    expect(html).not.toContain('还没有发出过分享');
  });

  it('加载更多失败：保留列表、提示加载更多失败并给出重试入口，仍可再次点击加载更多', async () => {
    vi.mocked(shareManageApi.list).mockResolvedValueOnce(makePage(1, 1, [makeLink('a')], 2, true));
    await share.openView();
    vi.mocked(shareManageApi.list).mockRejectedValueOnce('ERR_NETWORK:网络不可用');
    await share.loadMore();
    const html = await render(ShareManageView);
    expect(html).toContain('data-testid="share-inline-error"');
    expect(html).toContain('加载更多失败（已保留当前列表）：网络不可用');
    expect(html).toContain('重试加载更多');
    expect(html).toContain('已显示 1 条，共 2 条');
    expect(html).toContain('data-testid="share-load-more"');
    expect(html).not.toContain('data-testid="share-loading"');
  });

  it('部分取消失败：显示成功/失败条数、失败项名称与原因（无 ERR_ 前缀），并提供重试失败项；列表不留假成功', async () => {
    vi.mocked(shareManageApi.list).mockResolvedValueOnce(makePage(1, 1, [makeLink('a'), makeLink('b'), makeLink('c')], 3, false));
    await share.openView();
    share.toggleSelectAll();
    share.requestRevoke(share.selectedLinks.value.map((l) => ({ linkId: l.linkId, name: share.displayName(l) })));
    vi.mocked(shareManageApi.revoke).mockResolvedValueOnce({
      total: 3,
      succeeded: 1,
      failed: [
        { linkId: 'b', error: 'ERR_API:无权限取消该分享' },
        { linkId: 'c', error: 'ERR_API:分享不存在' },
      ],
      allSucceeded: false,
    });
    vi.mocked(shareManageApi.list).mockResolvedValueOnce(makePage(1, 1, [makeLink('b'), makeLink('c')], 2, false));
    await share.confirmRevoke();

    const html = await render(ShareManageView);
    expect(html).toContain('data-testid="share-revoke-report"');
    expect(html).toContain('取消结果：成功 1 条，失败 2 条（共 3 条）');
    expect(html).toContain('资料-b：无权限取消该分享');
    expect(html).toContain('资料-c：分享不存在');
    expect(html).not.toContain('ERR_API:');
    expect(html).toContain('重试失败项');
    expect(html).toContain('data-testid="share-retry-failed"');
    expect(html).toContain('data-testid="share-report-refresh"');
    expect(html).toContain('data-testid="share-dismiss-report"');
    // 列表以刷新结果为准：仅剩 b、c；已选清零
    expect(html).toContain('已显示 2 条');
    expect(html).not.toContain('资料-a');
    expect(html.match(/data-testid="share-item"/g)?.length).toBe(2);
    expect(html).toMatch(/已选 <strong class="num"[^>]*>0<\/strong> 条/);
    expect(html).toContain('report-partial');
  });

  it('全部取消失败：错误样式报告，不显示成功字样，失败项仍可重试', async () => {
    vi.mocked(shareManageApi.list).mockResolvedValueOnce(makePage(1, 1, [makeLink('a', { name: '资料甲' })], 1, false));
    await share.openView();
    share.requestRevoke([{ linkId: 'a', name: '资料甲' }]);
    vi.mocked(shareManageApi.revoke).mockResolvedValueOnce({
      total: 1,
      succeeded: 0,
      failed: [{ linkId: 'a', error: 'ERR_API:服务端返回未成功' }],
      allSucceeded: false,
    });
    await share.confirmRevoke();
    const html = await render(ShareManageView);
    expect(html).toContain('data-testid="share-revoke-report"');
    expect(html).toContain('report-failed');
    expect(html).toContain('取消失败：1 条分享未能取消');
    expect(html).toContain('资料甲：服务端返回未成功');
    expect(html).not.toContain('已取消 1 条');
    expect(html).toContain('重试失败项');
    expect(html).toContain('资料甲');
  });

  it('没有失败时不渲染取消报告横幅', async () => {
    const html = await render(ShareManageView);
    expect(html).not.toContain('data-testid="share-revoke-report"');
    expect(share.state.report).toBeNull();
  });
});
