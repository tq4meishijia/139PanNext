import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { RecycleItem, RecycleListResult, RecycleTaskResult } from '../types/api';
import { __resetRecycleStoreForTests, useRecycleStore } from './recycle';
import { useUiStore } from './ui';

const api = vi.hoisted(() => ({
  list: vi.fn(),
  restore: vi.fn(),
  deleteForever: vi.fn(),
  clear: vi.fn(),
}));
vi.mock('../api/recycle', () => ({ recycleApi: api }));

function item(id: string, over: Partial<RecycleItem> = {}): RecycleItem {
  return {
    id,
    name: `${id}.txt`,
    size: 1024,
    isDir: false,
    trashedAt: '2026-12-01T08:00:00Z',
    trashedReason: '用户删除',
    remainingTime: '7天',
    remainingDays: 7,
    parentId: 'root',
    trashPath: '/我的文件',
    ...over,
  };
}

function page(items: RecycleItem[], nextCursor: string | null = null): RecycleListResult {
  return { items, nextCursor };
}

function task(over: Partial<RecycleTaskResult> = {}): RecycleTaskResult {
  return { taskId: 't-1', status: 'Succeed', taskType: 'recycle', failures: [], ...over };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function ids(store: ReturnType<typeof useRecycleStore>): string[] {
  return store.state.items.map((it) => it.id);
}

function lastToast(ui: ReturnType<typeof useUiStore>) {
  return ui.state.toasts[ui.state.toasts.length - 1];
}

describe('recycle store（F01 回收站）', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    __resetRecycleStoreForTests();
    api.list.mockReset();
    api.restore.mockReset();
    api.deleteForever.mockReset();
    api.clear.mockReset();
    useUiStore().state.toasts.splice(0);
  });

  afterEach(() => {
    vi.runOnlyPendingTimers();
    vi.useRealTimers();
  });

  describe('列表加载与分页', () => {
    it('首次加载：展示加载态并写入列表、游标与已加载标记', async () => {
      const store = useRecycleStore();
      const pending = deferred<RecycleListResult>();
      api.list.mockReturnValueOnce(pending.promise);
      const loading = store.load();
      expect(store.state.loading).toBe(true);
      expect(store.state.hasLoaded).toBe(false);
      expect(store.hasMore.value).toBe(false);
      pending.resolve(page([item('a'), item('b')], 'cursor-2'));
      await loading;
      expect(store.state.loading).toBe(false);
      expect(store.state.hasLoaded).toBe(true);
      expect(ids(store)).toEqual(['a', 'b']);
      expect(store.state.nextCursor).toBe('cursor-2');
      expect(store.hasMore.value).toBe(true);
      expect(store.state.error).toBeNull();
      expect(api.list).toHaveBeenCalledWith({});
    });

    it('空回收站：正常结束为空态，不报错且没有“加载更多”', async () => {
      const store = useRecycleStore();
      api.list.mockResolvedValueOnce(page([], null));
      await store.load();
      expect(store.state.items).toEqual([]);
      expect(store.state.hasLoaded).toBe(true);
      expect(store.state.error).toBeNull();
      expect(store.state.loading).toBe(false);
      expect(store.hasMore.value).toBe(false);
      // 没有游标时 loadMore 不发请求
      await store.loadMore();
      expect(api.list).toHaveBeenCalledTimes(1);
    });

    it('容错服务端脏数据：丢弃缺 id 的条目与非数组 items，不崩溃', async () => {
      const store = useRecycleStore();
      api.list.mockResolvedValueOnce({
        items: [{ id: '', name: 'bad' }, null, item('ok')],
        nextCursor: undefined,
      } as unknown as RecycleListResult);
      await store.load();
      expect(ids(store)).toEqual(['ok']);
      expect(store.state.nextCursor).toBe('');
      expect(store.hasMore.value).toBe(false);

      __resetRecycleStoreForTests();
      api.list.mockResolvedValueOnce({ items: null, nextCursor: 123 } as unknown as RecycleListResult);
      await store.load();
      expect(store.state.items).toEqual([]);
      expect(store.state.nextCursor).toBe('');
      expect(store.state.error).toBeNull();
    });

    it('加载更多：携带游标续页、追加并去重，加载完后按钮消失', async () => {
      const store = useRecycleStore();
      api.list.mockResolvedValueOnce(page([item('a', { name: '旧名字' })], 'cursor-2'));
      await store.load();

      const more = deferred<RecycleListResult>();
      api.list.mockReturnValueOnce(more.promise);
      const p = store.loadMore();
      expect(store.state.loadingMore).toBe(true);
      // 重复点击加载更多被忽略
      await store.loadMore();
      expect(api.list).toHaveBeenCalledTimes(2);
      expect(api.list).toHaveBeenLastCalledWith({ cursor: 'cursor-2' });
      more.resolve(page([item('a', { name: '重复项' }), item('b')], 'cursor-3'));
      await p;
      expect(store.state.loadingMore).toBe(false);
      expect(store.state.items.map((it) => it.id)).toEqual(['a', 'b']);
      // 已存在的条目保留原对象，不重复追加
      expect(store.state.items[0].name).toBe('旧名字');
      expect(store.state.nextCursor).toBe('cursor-3');
      expect(store.hasMore.value).toBe(true);

      api.list.mockResolvedValueOnce(page([item('c')], null));
      await store.loadMore();
      expect(api.list).toHaveBeenLastCalledWith({ cursor: 'cursor-3' });
      expect(ids(store)).toEqual(['a', 'b', 'c']);
      expect(store.state.nextCursor).toBe('');
      expect(store.hasMore.value).toBe(false);
      expect(store.state.error).toBeNull();

      await store.loadMore();
      // 游标已空，再次点击不再发请求
      expect(api.list).toHaveBeenCalledTimes(3);
    });

    it('加载更多失败：保留已有列表与游标，仅在 moreError 提示，可重试成功', async () => {
      const store = useRecycleStore();
      api.list.mockResolvedValueOnce(page([item('a')], 'cursor-2'));
      await store.load();
      api.list.mockRejectedValueOnce('ERR_NETWORK:网络不可用');
      await store.loadMore();
      expect(store.state.moreError).toBe('网络不可用');
      expect(store.state.error).toBeNull();
      expect(store.state.loadingMore).toBe(false);
      expect(ids(store)).toEqual(['a']);
      expect(store.state.nextCursor).toBe('cursor-2');
      expect(store.hasMore.value).toBe(true);

      api.list.mockResolvedValueOnce(page([item('b')], null));
      await store.loadMore();
      expect(api.list).toHaveBeenLastCalledWith({ cursor: 'cursor-2' });
      expect(store.state.moreError).toBe('');
      expect(ids(store)).toEqual(['a', 'b']);
      expect(store.state.nextCursor).toBe('');
    });

    it('首次加载失败：记录可展示的错误结构，重试成功后清除错误', async () => {
      const store = useRecycleStore();
      api.list.mockRejectedValueOnce('ERR_NETWORK:网络不可用');
      await store.load();
      expect(store.state.error).toEqual({ code: 'ERR_NETWORK', message: '网络不可用' });
      expect(store.state.items).toEqual([]);
      expect(store.state.loading).toBe(false);
      expect(store.hasMore.value).toBe(false);

      api.list.mockRejectedValueOnce('ERR_AUTH:当前未登录，请先登录后再查看回收站');
      await store.refresh();
      expect(store.state.error).toEqual({ code: 'ERR_AUTH', message: '当前未登录，请先登录后再查看回收站' });

      api.list.mockResolvedValueOnce(page([item('a')], null));
      await store.refresh();
      expect(store.state.error).toBeNull();
      expect(store.state.hasLoaded).toBe(true);
      expect(ids(store)).toEqual(['a']);
    });

    it('刷新失败（已有列表）：保留旧列表并在 error 提示，随后重试恢复', async () => {
      const store = useRecycleStore();
      api.list.mockResolvedValueOnce(page([item('a')], 'c1'));
      await store.load();
      api.list.mockRejectedValueOnce('ERR_API:服务端开小差了');
      await store.refresh();
      expect(store.state.error).toEqual({ code: 'ERR_API', message: '服务端开小差了' });
      expect(ids(store)).toEqual(['a']);
      expect(store.state.loading).toBe(false);

      api.list.mockResolvedValueOnce(page([item('a'), item('b')], null));
      await store.refresh();
      expect(store.state.error).toBeNull();
      expect(ids(store)).toEqual(['a', 'b']);
      expect(store.state.nextCursor).toBe('');
    });

    it('防重入：加载中重复刷新只发一次请求；刷新会作废在途的加载更多响应', async () => {
      const store = useRecycleStore();
      const first = deferred<RecycleListResult>();
      api.list.mockReturnValueOnce(first.promise);
      const p1 = store.load();
      const p2 = store.load();
      expect(api.list).toHaveBeenCalledTimes(1);
      first.resolve(page([item('a')], 'c1'));
      await Promise.all([p1, p2]);
      expect(ids(store)).toEqual(['a']);

      // 加载更多在途时刷新：旧响应被丢弃，不覆盖新列表、不残留 loadingMore
      const slowMore = deferred<RecycleListResult>();
      api.list.mockReturnValueOnce(slowMore.promise);
      const more = store.loadMore();
      expect(store.state.loadingMore).toBe(true);
      api.list.mockResolvedValueOnce(page([item('x')], null));
      await store.refresh();
      expect(ids(store)).toEqual(['x']);
      expect(store.state.nextCursor).toBe('');
      expect(store.state.loadingMore).toBe(false);
      slowMore.resolve(page([item('b')], 'c9'));
      await more;
      expect(ids(store)).toEqual(['x']);
      expect(store.state.nextCursor).toBe('');
      expect(store.state.loading).toBe(false);
      expect(store.state.loadingMore).toBe(false);
    });

    it('reset（退出/切换账号）：清空全部状态并作废在途响应', async () => {
      const store = useRecycleStore();
      api.list.mockResolvedValueOnce(page([item('a'), item('b')], 'c1'));
      await store.load();
      store.toggleSelect('a');
      store.state.notice = { type: 'warning', message: '旧提示' };
      store.state.moreError = '旧错误';
      store.state.error = { code: 'ERR_X', message: '旧错误' };
      store.reset();
      expect(store.state.items).toEqual([]);
      expect(store.state.selectedIds).toEqual([]);
      expect(store.state.nextCursor).toBe('');
      expect(store.state.hasLoaded).toBe(false);
      expect(store.state.error).toBeNull();
      expect(store.state.moreError).toBe('');
      expect(store.state.notice).toBeNull();
      expect(store.state.loading).toBe(false);
      expect(store.busy.value).toBe(false);

      const pending = deferred<RecycleListResult>();
      api.list.mockReturnValueOnce(pending.promise);
      const p = store.load();
      expect(store.state.loading).toBe(true);
      store.reset();
      expect(store.state.loading).toBe(false);
      pending.resolve(page([item('stale')], 'c9'));
      await p;
      expect(store.state.items).toEqual([]);
      expect(store.state.nextCursor).toBe('');
    });
  });

  describe('选择', () => {
    beforeEach(async () => {
      const store = useRecycleStore();
      api.list.mockResolvedValueOnce(page([item('a'), item('b'), item('c')], null));
      await store.load();
    });

    it('单选/取消、未知 id 忽略、全选与取消全选、取消选择', () => {
      const store = useRecycleStore();
      expect(store.selectedCount.value).toBe(0);
      store.toggleSelect('a');
      store.toggleSelect('a'); // 再点取消
      expect(store.state.selectedIds).toEqual([]);
      store.toggleSelect('a');
      store.toggleSelect('missing');
      expect(store.state.selectedIds).toEqual(['a']);
      expect(store.selectedCount.value).toBe(1);
      expect(store.selectedItems.value.map((it) => it.id)).toEqual(['a']);
      expect(store.allSelected.value).toBe(false);

      store.selectAll();
      expect(store.state.selectedIds).toEqual(['a', 'b', 'c']);
      expect(store.allSelected.value).toBe(true);
      expect(store.selectedCount.value).toBe(3);
      store.selectAll();
      expect(store.state.selectedIds).toEqual([]);
      expect(store.allSelected.value).toBe(false);

      store.toggleSelect('b');
      store.clearSelection();
      expect(store.state.selectedIds).toEqual([]);
    });

    it('刷新后自动剔除已不存在条目的选中态', async () => {
      const store = useRecycleStore();
      store.toggleSelect('a');
      store.toggleSelect('b');
      api.list.mockResolvedValueOnce(page([item('b'), item('d')], null));
      await store.refresh();
      expect(store.state.selectedIds).toEqual(['b']);
      expect(store.selectedCount.value).toBe(1);
      store.toggleSelect('d');
      expect(store.state.selectedIds).toEqual(['b', 'd']);
    });
  });

  describe('还原', () => {
    async function setup(store: ReturnType<typeof useRecycleStore>, next: RecycleListResult) {
      api.list.mockResolvedValueOnce(page([item('a'), item('b'), item('c')], 'c1'));
      await store.load();
      api.list.mockResolvedValueOnce(next);
    }

    it('成功：提交所选 id，进行中反馈任务状态并防重复点击，完成后刷新列表并提示成功', async () => {
      const store = useRecycleStore();
      const ui = useUiStore();
      await setup(store, page([item('c')], null));
      const pending = deferred<RecycleTaskResult>();
      api.restore.mockReturnValueOnce(pending.promise);
      store.toggleSelect('a');
      store.toggleSelect('b');

      const running = store.restoreSelected();
      expect(api.restore).toHaveBeenCalledTimes(1);
      expect(api.restore).toHaveBeenCalledWith(['a', 'b']);
      expect(store.state.action).toBe('restore');
      expect(store.busy.value).toBe(true);
      expect(store.state.notice).toMatchObject({ type: 'progress' });
      expect(store.state.notice?.message).toContain('正在还原 2 项，等待服务端任务完成');
      expect(store.state.notice?.message).not.toContain('已还原');

      // 任务进行中：重复点击/重复提交被忽略；不可改选择、不可开危险确认、不可关进度提示
      await expect(store.restoreSelected()).resolves.toBe(false);
      store.toggleSelect('c');
      store.requestDeleteForever();
      store.requestClear();
      store.dismissNotice();
      expect(store.state.selectedIds).toEqual(['a', 'b']);
      expect(store.state.confirmDelete).toBe(false);
      expect(store.state.confirmClear).toBe(false);
      expect(store.state.notice?.type).toBe('progress');
      expect(api.restore).toHaveBeenCalledTimes(1);
      expect(api.deleteForever).not.toHaveBeenCalled();
      expect(api.clear).not.toHaveBeenCalled();
      // 任务完成前尚未刷新
      expect(api.list).toHaveBeenCalledTimes(1);

      pending.resolve(task({ taskId: 'task-restore-1', status: 'Succeed', taskType: 'restore' }));
      await expect(running).resolves.toBe(true);

      expect(api.list).toHaveBeenCalledTimes(2);
      expect(api.list).toHaveBeenLastCalledWith({});
      expect(ids(store)).toEqual(['c']);
      expect(store.state.nextCursor).toBe('');
      expect(store.state.selectedIds).toEqual([]);
      expect(store.state.action).toBe('');
      expect(store.busy.value).toBe(false);
      expect(store.state.error).toBeNull();
      expect(store.state.notice).toMatchObject({ type: 'success', message: '已还原 2 项' });
      expect(lastToast(ui)).toMatchObject({ type: 'success', message: '已还原 2 项' });

      store.dismissNotice();
      expect(store.state.notice).toBeNull();
    });

    it('部分失败：warning 提示成功/失败数量并附服务端明细，列表以刷新结果为准', async () => {
      const store = useRecycleStore();
      const ui = useUiStore();
      await setup(store, page([item('a'), item('c')], null));
      store.toggleSelect('a');
      store.toggleSelect('b');
      api.restore.mockResolvedValueOnce(
        task({ status: 'Succeed', failures: [{ path: 'b', error: '文件不存在或已被还原' }] }),
      );
      const ok = await store.restoreSelected();
      expect(ok).toBe(true);
      expect(store.state.notice).toMatchObject({
        type: 'warning',
        message: '已还原 1 项，1 项失败。失败明细见下方或通知。',
        details: [{ path: 'b', reason: '文件不存在或已被还原' }],
      });
      expect(lastToast(ui)).toMatchObject({
        type: 'warning',
        message: '已还原 1 项，1 项失败',
        details: [{ path: 'b', reason: '文件不存在或已被还原' }],
      });
      expect(api.list).toHaveBeenCalledTimes(2);
      expect(ids(store)).toEqual(['a', 'c']);
      expect(store.state.selectedIds).toEqual([]);
      expect(store.state.action).toBe('');
    });

    it('全部失败（任务 Succeed 但每条都失败）：error 提示并保留明细，不算成功', async () => {
      const store = useRecycleStore();
      const ui = useUiStore();
      await setup(store, page([item('a'), item('c')], null));
      store.toggleSelect('a');
      api.restore.mockResolvedValueOnce(task({ failures: [{ path: 'a', error: '节点不可用' }] }));
      await store.restoreSelected();
      expect(store.state.notice).toMatchObject({
        type: 'error',
        message: '还原失败：1 项均未成功',
        details: [{ path: 'a', reason: '节点不可用' }],
      });
      expect(lastToast(ui)).toMatchObject({ type: 'error', message: '还原失败：1 项均未成功' });
      expect(ids(store)).toEqual(['a', 'c']);
      expect(store.state.action).toBe('');
    });

    it('服务端业务失败（任务 Failed 等 ERR_*）：反馈失败原因、不假成功，并刷新列表', async () => {
      const store = useRecycleStore();
      const ui = useUiStore();
      await setup(store, page([item('a'), item('b'), item('c')], 'c1'));
      store.toggleSelect('a');
      store.toggleSelect('b');
      api.restore.mockRejectedValueOnce('ERR_API:回收站还原失败：空间不足或会员已过期');
      const ok = await store.restoreSelected();
      expect(ok).toBe(false);
      expect(store.state.notice).toMatchObject({
        type: 'error',
        message: '还原失败：回收站还原失败：空间不足或会员已过期',
      });
      expect(lastToast(ui)).toMatchObject({ type: 'error', message: '还原失败：回收站还原失败：空间不足或会员已过期' });
      expect(api.list).toHaveBeenCalledTimes(2);
      expect(ids(store)).toEqual(['a', 'b', 'c']);
      // 失败/超时不替用户清空选择，便于直接重试
      expect(store.state.selectedIds).toEqual(['a', 'b']);
      expect(store.state.action).toBe('');
      expect(store.state.error).toBeNull();
    });

    it('任务超时（ERR_TIMEOUT）：提示可能仍在服务端执行，不显示成功，刷新列表', async () => {
      const store = useRecycleStore();
      const ui = useUiStore();
      await setup(store, page([item('a'), item('c')], null));
      store.toggleSelect('a');
      api.restore.mockRejectedValueOnce(
        'ERR_TIMEOUT:回收站任务轮询超时（60 秒，taskId=t1，最后状态=Running）；任务可能仍在服务端执行，请稍后刷新回收站确认',
      );
      const ok = await store.restoreSelected();
      expect(ok).toBe(false);
      expect(store.state.notice?.type).toBe('error');
      expect(store.state.notice?.message).toContain('还原失败：回收站任务轮询超时');
      expect(store.state.notice?.message).toContain('任务可能仍在服务端执行');
      expect(store.state.notice?.message).not.toContain('已还原');
      expect(lastToast(ui)?.type).toBe('error');
      expect(api.list).toHaveBeenCalledTimes(2);
      expect(ids(store)).toEqual(['a', 'c']);
      expect(store.state.action).toBe('');
      expect(store.state.loading).toBe(false);
    });

    it('未选择任何项目时还原不发请求', async () => {
      const store = useRecycleStore();
      api.list.mockResolvedValueOnce(page([item('a')], null));
      await store.load();
      await expect(store.restoreSelected()).resolves.toBe(false);
      expect(api.restore).not.toHaveBeenCalled();
      expect(store.state.notice).toBeNull();
    });

    it('还原成功后刷新失败：保留成功事实（已从本地移除）并同时报刷新错误', async () => {
      const store = useRecycleStore();
      await setup(store, page([item('c')], null));
      // 覆盖 setup 的第二次 list mock：刷新走网络错误
      api.list.mockReset();
      api.list.mockRejectedValueOnce('ERR_NETWORK:网络不可用');
      store.toggleSelect('a');
      api.restore.mockResolvedValueOnce(task());
      await store.restoreSelected();
      expect(store.state.notice).toMatchObject({ type: 'success', message: '已还原 1 项' });
      // 先乐观移除已还原条目，刷新失败时不再展示它
      expect(store.state.items.some((it) => it.id === 'a')).toBe(false);
      expect(store.state.error).toEqual({ code: 'ERR_NETWORK', message: '网络不可用' });
      expect(store.state.loading).toBe(false);
      expect(store.state.action).toBe('');
    });
  });

  describe('永久删除（二次确认）', () => {
    async function setup(store: ReturnType<typeof useRecycleStore>) {
      api.list.mockResolvedValueOnce(page([item('a'), item('b')], 'c1'));
      await store.load();
    }

    it('必须二次确认：未选择不弹窗；取消不发请求；未确认状态直接调用无效', async () => {
      const store = useRecycleStore();
      await setup(store);
      store.requestDeleteForever();
      expect(store.state.confirmDelete).toBe(false);

      store.toggleSelect('a');
      store.requestDeleteForever();
      expect(store.state.confirmDelete).toBe(true);
      expect(api.deleteForever).not.toHaveBeenCalled();
      store.cancelDeleteForever();
      expect(store.state.confirmDelete).toBe(false);
      expect(api.deleteForever).not.toHaveBeenCalled();
      await expect(store.confirmDeleteForever()).resolves.toBe(false);
      expect(api.deleteForever).not.toHaveBeenCalled();
      expect(store.state.action).toBe('');
      expect(store.state.notice).toBeNull();
    });

    it('确认后执行：进行中反馈并禁重复提交，成功后移除并刷新、提示不可恢复操作的完成结果', async () => {
      const store = useRecycleStore();
      const ui = useUiStore();
      await setup(store);
      api.list.mockResolvedValueOnce(page([item('b')], null));
      const pending = deferred<RecycleTaskResult>();
      api.deleteForever.mockReturnValueOnce(pending.promise);
      store.toggleSelect('a');
      store.requestDeleteForever();
      const running = store.confirmDeleteForever();
      expect(api.deleteForever).toHaveBeenCalledWith(['a']);
      expect(store.state.action).toBe('delete');
      expect(store.state.notice).toMatchObject({ type: 'progress' });
      expect(store.state.notice?.message).toContain('正在永久删除 1 项，等待服务端任务完成');
      // 进行中：确认弹窗保持打开（busy）、第二次确认无效、取消按钮无效
      expect(store.state.confirmDelete).toBe(true);
      store.cancelDeleteForever();
      expect(store.state.confirmDelete).toBe(true);
      await expect(store.confirmDeleteForever()).resolves.toBe(false);
      expect(api.deleteForever).toHaveBeenCalledTimes(1);

      pending.resolve(task({ taskType: 'delete' }));
      await expect(running).resolves.toBe(true);
      expect(store.state.confirmDelete).toBe(false);
      expect(store.state.action).toBe('');
      expect(store.state.selectedIds).toEqual([]);
      expect(store.state.notice).toMatchObject({ type: 'success', message: '已永久删除 1 项' });
      expect(store.state.notice?.message).not.toContain('回收站');
      expect(lastToast(ui)).toMatchObject({ type: 'success', message: '已永久删除 1 项' });
      expect(api.list).toHaveBeenCalledTimes(2);
      expect(ids(store)).toEqual(['b']);
    });

    it('部分失败：warning 显示成功与失败数量、明细；失败项保留在刷新结果中', async () => {
      const store = useRecycleStore();
      const ui = useUiStore();
      await setup(store);
      store.toggleSelect('a');
      store.toggleSelect('b');
      api.deleteForever.mockResolvedValueOnce(task({ failures: [{ path: 'b', error: '无权删除' }] }));
      api.list.mockResolvedValueOnce(page([item('b')], null));
      store.requestDeleteForever();
      await store.confirmDeleteForever();
      expect(store.state.notice).toMatchObject({
        type: 'warning',
        message: '已永久删除 1 项，1 项失败。失败明细见下方或通知。',
        details: [{ path: 'b', reason: '无权删除' }],
      });
      expect(lastToast(ui)).toMatchObject({ type: 'warning', message: '已永久删除 1 项，1 项失败' });
      expect(ids(store)).toEqual(['b']);
      expect(store.state.confirmDelete).toBe(false);
      expect(store.state.selectedIds).toEqual([]);
    });

    it('全部失败：error 提示并附明细，不显示成功', async () => {
      const store = useRecycleStore();
      await setup(store);
      store.toggleSelect('a');
      store.toggleSelect('b');
      api.deleteForever.mockResolvedValueOnce(
        task({ failures: [{ path: 'a', error: '原因A' }, { path: 'b', error: '原因B' }] }),
      );
      api.list.mockResolvedValueOnce(page([item('a'), item('b')], 'c1'));
      store.requestDeleteForever();
      await store.confirmDeleteForever();
      expect(store.state.notice).toMatchObject({
        type: 'error',
        message: '永久删除失败：2 项均未成功',
        details: [{ path: 'a', reason: '原因A' }, { path: 'b', reason: '原因B' }],
      });
      expect(ids(store)).toEqual(['a', 'b']);
      expect(store.state.confirmDelete).toBe(false);
      expect(store.state.action).toBe('');
    });

    it('服务端业务失败：错误透传、通知为 error、关闭确认框并刷新', async () => {
      const store = useRecycleStore();
      const ui = useUiStore();
      await setup(store);
      store.toggleSelect('a');
      store.requestDeleteForever();
      api.deleteForever.mockRejectedValueOnce('ERR_FORBIDDEN:没有权限执行该操作');
      api.list.mockResolvedValueOnce(page([item('a'), item('b')], 'c1'));
      const ok = await store.confirmDeleteForever();
      expect(ok).toBe(false);
      expect(store.state.notice).toMatchObject({
        type: 'error',
        message: '永久删除失败：没有权限执行该操作',
      });
      expect(lastToast(ui)).toMatchObject({ type: 'error', message: '永久删除失败：没有权限执行该操作' });
      expect(store.state.confirmDelete).toBe(false);
      expect(store.state.action).toBe('');
      expect(ids(store)).toEqual(['a', 'b']);
      expect(api.list).toHaveBeenCalledTimes(2);
    });
  });

  describe('清空回收站（二次确认）', () => {
    it('空列表不弹确认；取消不发请求；未确认状态直接调用无效', async () => {
      const store = useRecycleStore();
      api.list.mockResolvedValueOnce(page([], null));
      await store.load();
      store.requestClear();
      expect(store.state.confirmClear).toBe(false);
      await expect(store.confirmClear()).resolves.toBe(false);
      expect(api.clear).not.toHaveBeenCalled();

      __resetRecycleStoreForTests();
      api.list.mockResolvedValueOnce(page([item('a')], null));
      await store.load();
      store.requestClear();
      expect(store.state.confirmClear).toBe(true);
      expect(api.clear).not.toHaveBeenCalled();
      store.cancelClear();
      expect(store.state.confirmClear).toBe(false);
      await expect(store.confirmClear()).resolves.toBe(false);
      expect(api.clear).not.toHaveBeenCalled();
    });

    it('确认清空：进行中反馈任务状态、防重复点击，成功后清空并刷新、提示成功', async () => {
      const store = useRecycleStore();
      const ui = useUiStore();
      api.list.mockResolvedValueOnce(page([item('a'), item('b')], 'c1'));
      await store.load();
      api.list.mockResolvedValueOnce(page([], null));
      const pending = deferred<RecycleTaskResult>();
      api.clear.mockReturnValueOnce(pending.promise);
      store.toggleSelect('a');
      store.requestClear();
      const running = store.confirmClear();
      expect(api.clear).toHaveBeenCalledTimes(1);
      expect(store.state.action).toBe('clear');
      expect(store.state.notice).toMatchObject({ type: 'progress' });
      expect(store.state.notice?.message).toContain('正在清空回收站，等待服务端任务完成');
      // 进行中：确认框保持打开、再次确认/取消均无效
      expect(store.state.confirmClear).toBe(true);
      store.cancelClear();
      expect(store.state.confirmClear).toBe(true);
      await expect(store.confirmClear()).resolves.toBe(false);
      expect(api.clear).toHaveBeenCalledTimes(1);
      expect(api.list).toHaveBeenCalledTimes(1);

      pending.resolve(task({ taskType: 'clear' }));
      await expect(running).resolves.toBe(true);
      expect(api.list).toHaveBeenCalledTimes(2);
      expect(store.state.confirmClear).toBe(false);
      expect(store.state.action).toBe('');
      expect(store.state.items).toEqual([]);
      expect(store.state.nextCursor).toBe('');
      expect(store.state.selectedIds).toEqual([]);
      expect(store.state.notice).toMatchObject({ type: 'success', message: '回收站已清空' });
      expect(lastToast(ui)).toMatchObject({ type: 'success', message: '回收站已清空' });
    });

    it('清空服务端失败：error 提示、不假成功，刷新后列表仍在', async () => {
      const store = useRecycleStore();
      const ui = useUiStore();
      api.list.mockResolvedValueOnce(page([item('a'), item('b')], null));
      await store.load();
      store.requestClear();
      api.clear.mockRejectedValueOnce('ERR_API:清空回收站任务失败：服务繁忙');
      api.list.mockResolvedValueOnce(page([item('a'), item('b')], null));
      const ok = await store.confirmClear();
      expect(ok).toBe(false);
      expect(store.state.notice).toMatchObject({
        type: 'error',
        message: '清空回收站失败：清空回收站任务失败：服务繁忙',
      });
      expect(lastToast(ui)).toMatchObject({ type: 'error', message: '清空回收站失败：清空回收站任务失败：服务繁忙' });
      expect(store.state.confirmClear).toBe(false);
      expect(store.state.action).toBe('');
      expect(ids(store)).toEqual(['a', 'b']);
      expect(api.list).toHaveBeenCalledTimes(2);
    });

    it('清空部分失败：warning 提示未完全成功并附明细，列表以刷新结果为准', async () => {
      const store = useRecycleStore();
      const ui = useUiStore();
      api.list.mockResolvedValueOnce(page([item('a'), item('b')], null));
      await store.load();
      store.requestClear();
      api.clear.mockResolvedValueOnce(task({ failures: [{ path: 'b', error: '项目被占用' }] }));
      api.list.mockResolvedValueOnce(page([item('b')], null));
      await store.confirmClear();
      expect(store.state.notice).toMatchObject({
        type: 'warning',
        message: '清空回收站未完全成功：1 项未能删除，请核对下方明细与刷新后的列表。',
        details: [{ path: 'b', reason: '项目被占用' }],
      });
      expect(lastToast(ui)).toMatchObject({ type: 'warning', message: '清空回收站未完全成功：1 项未能删除' });
      expect(ids(store)).toEqual(['b']);
      expect(store.state.confirmClear).toBe(false);
      expect(store.state.action).toBe('');
    });

    it('清空任务超时：提示可能仍在服务端执行、不显示成功、刷新列表', async () => {
      const store = useRecycleStore();
      api.list.mockResolvedValueOnce(page([item('a')], null));
      await store.load();
      store.requestClear();
      api.clear.mockRejectedValueOnce('ERR_TIMEOUT:回收站任务轮询超时（60 秒，taskId=t2，最后状态=Running）；任务可能仍在服务端执行，请稍后刷新回收站确认');
      api.list.mockResolvedValueOnce(page([item('a')], null));
      const ok = await store.confirmClear();
      expect(ok).toBe(false);
      expect(store.state.notice?.type).toBe('error');
      expect(store.state.notice?.message).toContain('清空回收站失败：回收站任务轮询超时');
      expect(store.state.notice?.message).not.toContain('已清空');
      expect(store.state.confirmClear).toBe(false);
      expect(ids(store)).toEqual(['a']);
      expect(api.list).toHaveBeenCalledTimes(2);
    });

    it('还原/永久删除进行中不能打开清空确认；清空进行中不能触发其它危险操作', async () => {
      const store = useRecycleStore();
      api.list.mockResolvedValueOnce(page([item('a'), item('b')], null));
      await store.load();
      const pending = deferred<RecycleTaskResult>();
      api.clear.mockReturnValueOnce(pending.promise);
      store.requestClear();
      const running = store.confirmClear();
      expect(store.state.action).toBe('clear');
      store.requestDeleteForever();
      store.requestClear();
      store.toggleSelect('a');
      expect(store.state.confirmDelete).toBe(false);
      expect(store.state.selectedIds).toEqual([]);
      expect(api.clear).toHaveBeenCalledTimes(1);
      expect(api.deleteForever).not.toHaveBeenCalled();
      expect(api.restore).not.toHaveBeenCalled();
      api.list.mockResolvedValueOnce(page([], null));
      pending.resolve(task());
      await running;
      expect(store.state.items).toEqual([]);
    });
  });

  describe('清理后的列表状态', () => {
    it('清空成功但刷新失败：本地先清空，并同时保留成功提示与刷新错误', async () => {
      const store = useRecycleStore();
      api.list.mockResolvedValueOnce(page([item('a')], null));
      await store.load();
      store.requestClear();
      api.clear.mockResolvedValueOnce(task());
      api.list.mockRejectedValueOnce('ERR_NETWORK:请求超时');
      await store.confirmClear();
      expect(store.state.notice).toMatchObject({ type: 'success', message: '回收站已清空' });
      expect(store.state.items).toEqual([]);
      expect(store.state.nextCursor).toBe('');
      expect(store.state.error).toEqual({ code: 'ERR_NETWORK', message: '请求超时' });
      expect(store.state.loading).toBe(false);
      expect(store.state.action).toBe('');
    });
  });
});
