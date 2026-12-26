import { describe, expect, it, vi } from 'vitest';
import type {
  DragBeginResult,
  DragClaimResult,
  DragExecuteResult,
  DragPayloadItem,
} from '../../api/crossWindowDrag';
import { createDragSource, createDragTarget } from './dragController';

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (v: T) => void;
  reject: (e?: unknown) => void;
}
function deferred<T>(): Deferred<T> {
  let resolve!: (v: T) => void;
  let reject!: (e?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const ITEMS: DragPayloadItem[] = [
  { id: 'f1', name: 'a.txt', isDir: false, size: 10, path: '/docs/a.txt' },
  { id: 'd1', name: 'sub', isDir: true, size: 0, path: '/docs/sub' },
];
const FILES_ONLY: DragPayloadItem[] = [ITEMS[0]];

function claimResult(token = 'tok-1'): DragClaimResult {
  return { sessionId: 'sess-1', sourceWindow: 'main', claimToken: token, items: ITEMS, ttlMs: 30_000 };
}

function result(over: Partial<DragExecuteResult> = {}): DragExecuteResult {
  return { action: 'download', succeeded: 2, failed: [], gids: ['g1', 'g2'], ...over };
}

function sourceApi() {
  return {
    begin: vi.fn<(items: DragPayloadItem[]) => Promise<DragBeginResult>>(),
    cancel: vi.fn<(sessionId: string) => Promise<void>>(),
  };
}

function targetApi() {
  return {
    claim: vi.fn<(sessionId: string) => Promise<DragClaimResult>>(),
    release: vi.fn<(sessionId: string, claimToken: string) => Promise<void>>(),
    execute: vi.fn<(sessionId: string, claimToken: string, action: 'download' | 'copy' | 'move', targetDir: string | null) => Promise<DragExecuteResult>>(),
  };
}

describe('F20 跨窗口拖拽 · 源窗口状态机', () => {
  it('begin：arming → pending，记录会话/count/TTL，并把 payload 原样交给后端', async () => {
    const api = sourceApi();
    const d = deferred<DragBeginResult>();
    api.begin.mockReturnValue(d.promise);
    const now = 5000;
    const src = createDragSource(api, () => now);
    expect(src.state.phase).toBe('idle');
    const p = src.begin(ITEMS);
    expect(src.state.phase).toBe('arming');
    expect(src.state.sessionId).toBeNull();
    expect(api.begin).toHaveBeenCalledWith(ITEMS);
    // arming 期间再次拖动被忽略，不会重复登记。
    expect(await src.begin(FILES_ONLY)).toBe(false);
    expect(api.begin).toHaveBeenCalledTimes(1);
    d.resolve({ sessionId: 'sess-1', ttlMs: 30_000 });
    expect(await p).toBe(true);
    expect(src.state.phase).toBe('pending');
    expect(src.state.sessionId).toBe('sess-1');
    expect(src.state.itemCount).toBe(2);
    expect(src.state.ttlMs).toBe(30_000);
    expect(src.state.remainingMs).toBe(30_000);
    expect(src.state.message).toContain('拖到另一窗口');
    expect(src.isActive()).toBe(true);
  });

  it('begin 失败：展示后端中文错误，不留下会话，可重新开始', async () => {
    const api = sourceApi();
    api.begin.mockRejectedValueOnce('ERR_CROSS_WINDOW_DOMAIN:仅支持当前账号的个人云新版');
    const src = createDragSource(api, () => 1000);
    expect(await src.begin(ITEMS)).toBe(false);
    expect(src.state.phase).toBe('error');
    expect(src.state.sessionId).toBeNull();
    expect(src.state.message).toBe('仅支持当前账号的个人云新版');
    expect(src.isActive()).toBe(false);

    api.begin.mockResolvedValueOnce({ sessionId: 'sess-2', ttlMs: 5000 });
    expect(await src.begin(ITEMS)).toBe(true);
    expect(src.state.phase).toBe('pending');
    expect(src.state.sessionId).toBe('sess-2');
    expect(src.state.message).not.toContain('ERR_');
  });

  it('onClaimed / onReleased：只对匹配当前会话的事件生效', async () => {
    const api = sourceApi();
    api.begin.mockResolvedValue({ sessionId: 'sess-1', ttlMs: 30_000 });
    const src = createDragSource(api, () => 0);
    await src.begin(ITEMS);

    src.onClaimed('other-session');
    expect(src.state.phase).toBe('pending');
    src.onClaimed('sess-1');
    expect(src.state.phase).toBe('claimed');
    expect(src.state.message).toContain('另一窗口已接收');
    src.onReleased('other-session');
    expect(src.state.phase).toBe('claimed');
    src.onReleased('sess-1');
    expect(src.state.phase).toBe('pending');
    expect(src.state.sessionId).toBe('sess-1');
  });

  it('onDone：成功完成/部分失败/全部失败/目标取消，各自映射到终态与提示', async () => {
    const api = sourceApi();
    api.begin.mockResolvedValue({ sessionId: 'sess-1', ttlMs: 30_000 });
    const src = createDragSource(api, () => 0);
    await src.begin(ITEMS);
    src.onClaimed('sess-1');
    // 不匹配的会话事件被忽略。
    expect(src.onDone({ sessionId: 'other', action: 'download', succeeded: 1, failedCount: 0 })).toBe(false);
    expect(src.state.phase).toBe('claimed');

    expect(src.onDone({ sessionId: 'sess-1', action: 'copy', succeeded: 2, failedCount: 1 })).toBe(true);
    expect(src.state.phase).toBe('done');
    expect(src.state.message).toBe('已在另一窗口复制 2 项，1 项失败');
    expect(src.state.sessionId).toBeNull();
    // 终态后重复事件不再生效。
    expect(src.onDone({ sessionId: 'sess-1', action: 'download', succeeded: 1, failedCount: 0 })).toBe(false);

    // 全部失败（succeeded=0）：进入 error 并展示后端原因。
    await src.begin(ITEMS);
    src.onDone({ sessionId: 'sess-1', action: 'move', succeeded: 0, failedCount: 2, message: '目标目录不可写' });
    expect(src.state.phase).toBe('error');
    expect(src.state.message).toBe('目标目录不可写');

    // 无 message 时给通用提示。
    await src.begin(ITEMS);
    src.onDone({ sessionId: 'sess-1', action: 'move', succeeded: 0, failedCount: 1 });
    expect(src.state.phase).toBe('error');
    expect(src.state.message).toBe('移动失败：未完成任何项目');

    // 目标窗口在领取后取消 → cancelled。
    await src.begin(ITEMS);
    src.onClaimed('sess-1');
    src.onDone({ sessionId: 'sess-1', action: 'cancelled', succeeded: 0, failedCount: 0, message: '拖拽源窗口已取消该会话' });
    expect(src.state.phase).toBe('cancelled');
    expect(src.state.message).toBe('拖拽源窗口已取消该会话');
    src.reset();
    expect(src.state.phase).toBe('idle');
    expect(src.state.itemCount).toBe(0);
  });

  it('onGone：目标关闭/会话清理时取消当前拖拽；不匹配的会话与终态被忽略', async () => {
    const api = sourceApi();
    api.begin.mockResolvedValue({ sessionId: 'sess-1', ttlMs: 30_000 });
    const src = createDragSource(api, () => 0);
    await src.begin(ITEMS);
    expect(src.onGone('other')).toBe(false);
    expect(src.state.phase).toBe('pending');
    expect(src.onGone('sess-1')).toBe(true);
    expect(src.state.phase).toBe('cancelled');
    expect(src.state.message).toBe('拖拽会话已结束');
    expect(src.state.sessionId).toBeNull();
    expect(src.onGone('sess-1')).toBe(false);
  });

  it('cancel：调用后端撤回并进入 cancelled；后端失败不影响本地取消；空闲时不调用', async () => {
    const api = sourceApi();
    api.begin.mockResolvedValue({ sessionId: 'sess-1', ttlMs: 30_000 });
    api.cancel.mockResolvedValue(undefined);
    const src = createDragSource(api, () => 0);
    expect(await src.cancel()).toBe(false);
    expect(api.cancel).not.toHaveBeenCalled();
    await src.begin(ITEMS);
    expect(await src.cancel()).toBe(true);
    expect(api.cancel).toHaveBeenCalledWith('sess-1');
    expect(src.state.phase).toBe('cancelled');
    expect(src.state.sessionId).toBeNull();
    expect(src.state.message).toBe('已取消拖拽');
    // 终态再次 cancel 不调用后端。
    expect(await src.cancel()).toBe(false);
    expect(api.cancel).toHaveBeenCalledTimes(1);

    // 后端撤回失败（会话已被消费/过期）仍然保持本地取消。
    api.begin.mockResolvedValue({ sessionId: 'sess-2', ttlMs: 30_000 });
    api.cancel.mockRejectedValue('ERR_CROSS_WINDOW_SESSION_GONE:会话不存在');
    await src.begin(ITEMS);
    expect(await src.cancel()).toBe(true);
    expect(src.state.phase).toBe('cancelled');
    expect(src.state.message).toBe('已取消拖拽');
  });

  it('在 begin 返回前取消：迟到的登记结果会被立刻撤回，不会重新激活拖拽', async () => {
    const api = sourceApi();
    const d = deferred<DragBeginResult>();
    api.begin.mockReturnValue(d.promise);
    api.cancel.mockResolvedValue(undefined);
    const src = createDragSource(api, () => 0);
    const p = src.begin(ITEMS);
    expect(src.state.phase).toBe('arming');
    // arming 阶段取消：本地已取消，尚未拿到会话 id 无法调后端。
    expect(await src.cancel()).toBe(true);
    expect(src.state.phase).toBe('cancelled');
    expect(api.cancel).not.toHaveBeenCalled();
    d.resolve({ sessionId: 'late-sess', ttlMs: 30_000 });
    expect(await p).toBe(false);
    expect(api.cancel).toHaveBeenCalledWith('late-sess');
    expect(src.state.phase).toBe('cancelled');
    expect(src.state.sessionId).toBeNull();
    await new Promise((r) => setTimeout(r, 0));
    expect(src.state.phase).toBe('cancelled');
  });

  it('TTL：进入终态 expired 并提示重新拖拽；只能在 pending/claimed 递减', async () => {
    const api = sourceApi();
    api.begin.mockResolvedValue({ sessionId: 'sess-1', ttlMs: 30_000 });
    let now = 1000;
    const src = createDragSource(api, () => now);
    expect(src.tick(1500)).toBe(0);
    await src.begin(ITEMS);
    now = 9000;
    expect(src.tick(9000)).toBe(22_000);
    expect(src.state.remainingMs).toBe(22_000);
    expect(src.state.phase).toBe('pending');
    now = 30_999;
    expect(src.tick(30_999)).toBe(1);
    expect(src.state.phase).toBe('pending');
    now = 31_000;
    expect(src.tick(31_000)).toBe(0);
    expect(src.state.phase).toBe('expired');
    expect(src.state.sessionId).toBeNull();
    expect(src.state.message).toBe('拖拽已超时，请重新拖拽');
    // 过期后旧会话的 done 事件无效，可重新开始。
    expect(src.onDone({ sessionId: 'sess-1', action: 'download', succeeded: 1, failedCount: 0 })).toBe(false);
    expect(src.isActive()).toBe(false);
    api.begin.mockResolvedValue({ sessionId: 'sess-2', ttlMs: 5000 });
    expect(await src.begin(ITEMS)).toBe(true);
    expect(src.state.sessionId).toBe('sess-2');
  });
});

describe('F20 跨窗口拖拽 · 目标窗口状态机', () => {
  it('onPending：空闲时接受广播进入 available；活动期间忽略其它会话', () => {
    const api = targetApi();
    const tgt = createDragTarget(api, () => 1000);
    expect(tgt.onPending({ sessionId: '', sourceWindow: 'main', itemCount: 1, hasDir: false, ttlMs: 30_000 })).toBe(false);
    expect(tgt.state.phase).toBe('idle');
    expect(tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 2, hasDir: true, ttlMs: 30_000 })).toBe(true);
    expect(tgt.state.phase).toBe('available');
    expect(tgt.state.sessionId).toBe('sess-1');
    expect(tgt.state.sourceWindow).toBe('main');
    expect(tgt.state.itemCount).toBe(2);
    expect(tgt.state.hasDir).toBe(true);
    expect(tgt.state.remainingMs).toBe(30_000);
    expect(tgt.state.message).toContain('另一窗口拖来 2 项');
    // 已有待接收会话时忽略其它广播，不覆盖。
    expect(tgt.onPending({ sessionId: 'sess-2', sourceWindow: 'tabs-1', itemCount: 1, hasDir: false, ttlMs: 5000 })).toBe(false);
    expect(tgt.state.sessionId).toBe('sess-1');
    // 未进入接收区前不会调用后端。
    expect(api.claim).not.toHaveBeenCalled();
  });

  it('enterZone 领取成功：持有 claim token 与条目，重复调用不重复领取', async () => {
    const api = targetApi();
    api.claim.mockResolvedValue(claimResult());
    const tgt = createDragTarget(api, () => 2000);
    expect(await tgt.enterZone()).toBe(false);
    expect(api.claim).not.toHaveBeenCalled();
    tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 2, hasDir: true, ttlMs: 30_000 });

    const p = tgt.enterZone();
    expect(tgt.state.phase).toBe('claiming');
    expect(await p).toBe(true);
    expect(api.claim).toHaveBeenCalledWith('sess-1');
    expect(tgt.state.phase).toBe('claimed');
    expect(tgt.state.claimToken).toBe('tok-1');
    expect(tgt.state.items).toEqual(ITEMS);
    expect(tgt.state.hasDir).toBe(true);
    expect(tgt.state.itemCount).toBe(2);
    expect(tgt.state.remainingMs).toBe(30_000);
    expect(tgt.state.message).toContain('松开鼠标');
    // 已领取后 enterZone 不再触发领取。
    expect(await tgt.enterZone()).toBe(false);
    expect(api.claim).toHaveBeenCalledTimes(1);
  });

  it('enterZone 领取失败：进入 error 并展示错误，令牌/会话被清理；dismiss 后可接收新会话', async () => {
    const api = targetApi();
    api.claim.mockRejectedValueOnce('ERR_CROSS_WINDOW_CLAIMED:该会话已被其它窗口领取');
    const tgt = createDragTarget(api, () => 0);
    tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 2, hasDir: true, ttlMs: 30_000 });
    expect(await tgt.enterZone()).toBe(false);
    expect(tgt.state.phase).toBe('error');
    expect(tgt.state.message).toBe('该会话已被其它窗口领取');
    expect(tgt.state.error).toBe('该会话已被其它窗口领取');
    expect(tgt.state.sessionId).toBeNull();
    expect(tgt.state.claimToken).toBeNull();
    expect(tgt.state.items).toEqual([]);
    expect(tgt.dismiss()).toBe(true);
    expect(tgt.state.phase).toBe('idle');
    // 新的广播可以重新进入。
    expect(tgt.onPending({ sessionId: 'sess-9', sourceWindow: 'tabs-1', itemCount: 1, hasDir: false, ttlMs: 10_000 })).toBe(true);
    expect(tgt.state.phase).toBe('available');
  });

  it('claim 尚未返回时指针离开：结果被丢弃并归还令牌，不进入 claimed', async () => {
    const api = targetApi();
    const d = deferred<DragClaimResult>();
    api.claim.mockReturnValue(d.promise);
    api.release.mockResolvedValue(undefined);
    const tgt = createDragTarget(api, () => 0);
    tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 2, hasDir: true, ttlMs: 30_000 });
    const p = tgt.enterZone();
    expect(tgt.state.phase).toBe('claiming');
    expect(await tgt.leaveZone()).toBe(true);
    expect(tgt.state.phase).toBe('available');
    d.resolve(claimResult('tok-late'));
    expect(await p).toBe(false);
    await new Promise((r) => setTimeout(r, 0));
    expect(api.release).toHaveBeenCalledWith('sess-1', 'tok-late');
    expect(tgt.state.phase).toBe('available');
    expect(tgt.state.claimToken).toBeNull();
    // 之后可再次进入并正常领取到最新令牌。
    api.claim.mockResolvedValue(claimResult('tok-2'));
    expect(await tgt.enterZone()).toBe(true);
    expect(tgt.state.claimToken).toBe('tok-2');
  });

  it('leaveZone（已领取）：归还令牌回到 available；归还失败进入 error 并清理', async () => {
    const api = targetApi();
    api.claim.mockResolvedValue(claimResult());
    api.release.mockResolvedValueOnce(undefined);
    const tgt = createDragTarget(api, () => 0);
    expect(await tgt.leaveZone()).toBe(false);
    tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 2, hasDir: true, ttlMs: 30_000 });
    await tgt.enterZone();
    expect(await tgt.leaveZone()).toBe(true);
    expect(api.release).toHaveBeenCalledWith('sess-1', 'tok-1');
    expect(tgt.state.phase).toBe('available');
    expect(tgt.state.claimToken).toBeNull();
    expect(tgt.state.items).toEqual([]);
    expect(tgt.state.sessionId).toBe('sess-1');
    // available 状态下再 leave 不重复归还。
    expect(await tgt.leaveZone()).toBe(false);
    expect(api.release).toHaveBeenCalledTimes(1);

    // 再次进入后归还失败：error 并清空会话；因为令牌已被消费/过期。
    api.claim.mockResolvedValue(claimResult('tok-3'));
    await tgt.enterZone();
    api.release.mockRejectedValueOnce('ERR_CROSS_WINDOW_SESSION_GONE:拖拽会话已过期');
    expect(await tgt.leaveZone()).toBe(false);
    expect(tgt.state.phase).toBe('error');
    expect(tgt.state.message).toBe('拖拽会话已过期');
    expect(tgt.state.sessionId).toBeNull();
    expect(tgt.state.claimToken).toBeNull();
    expect(tgt.state.items).toEqual([]);
    expect(tgt.dismiss()).toBe(true);
  });

  it('execute 成功：单次消费，进入 result 展示成功数量与 gid 提示；重复执行不再调用后端', async () => {
    const api = targetApi();
    api.claim.mockResolvedValue({ ...claimResult(), items: FILES_ONLY });
    api.execute.mockResolvedValue(result({ action: 'download', succeeded: 1, failed: [], gids: ['g1'] }));
    const tgt = createDragTarget(api, () => 0);
    // 未领取时不能执行。
    expect(await tgt.execute('download', null)).toBe(false);
    expect(api.execute).not.toHaveBeenCalled();
    tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 1, hasDir: false, ttlMs: 30_000 });
    // available 不能直接执行。
    expect(await tgt.execute('download', null)).toBe(false);
    await tgt.enterZone();

    const p = tgt.execute('download', null);
    expect(tgt.state.phase).toBe('executing');
    expect(tgt.state.message).toContain('下载');
    // executing 期间重复点击不会再调用后端。
    expect(await tgt.execute('download', null)).toBe(false);
    expect(api.execute).toHaveBeenCalledTimes(1);
    expect(await p).toBe(true);
    expect(api.execute).toHaveBeenCalledWith('sess-1', 'tok-1', 'download', null);
    expect(tgt.state.phase).toBe('result');
    expect(tgt.state.result?.gids).toEqual(['g1']);
    expect(tgt.state.message).toBe('已下载 1 项');
    expect(tgt.state.sessionId).toBeNull();
    expect(tgt.state.claimToken).toBeNull();
    // 结果态不可再次执行/再次进入。
    expect(await tgt.execute('download', null)).toBe(false);
    expect(await tgt.enterZone()).toBe(false);
    expect(api.execute).toHaveBeenCalledTimes(1);
    // 结果态不接受新广播，dismiss 后可接收。
    expect(tgt.onPending({ sessionId: 'sess-new', sourceWindow: 'tabs-1', itemCount: 1, hasDir: false, ttlMs: 5000 })).toBe(false);
    expect(tgt.dismiss()).toBe(true);
    expect(tgt.state.phase).toBe('idle');
    expect(tgt.state.result).toBeNull();
    expect(tgt.onPending({ sessionId: 'sess-new', sourceWindow: 'tabs-1', itemCount: 1, hasDir: false, ttlMs: 5000 })).toBe(true);
  });

  it('execute 部分失败 / 全部失败：结果保留逐项错误并可展示；返回是否至少成功一项', async () => {
    const api = targetApi();
    api.claim.mockResolvedValue(claimResult());
    const tgt = createDragTarget(api, () => 0);
    tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 2, hasDir: true, ttlMs: 30_000 });
    await tgt.enterZone();

    api.execute.mockResolvedValueOnce(result({ action: 'copy', succeeded: 1, failed: [{ path: '/docs/sub', error: 'ERR_API:名称为 sub 的文件夹已存在' }], gids: [] }));
    expect(await tgt.execute('copy', '/目标目录')).toBe(true);
    expect(api.execute).toHaveBeenCalledWith('sess-1', 'tok-1', 'copy', '/目标目录');
    expect(tgt.state.phase).toBe('result');
    expect(tgt.state.result?.failed).toHaveLength(1);
    expect(tgt.state.message).toBe('已复制 1 项，1 项失败');
    tgt.dismiss();

    tgt.onPending({ sessionId: 'sess-2', sourceWindow: 'main', itemCount: 1, hasDir: false, ttlMs: 30_000 });
    await tgt.enterZone();
    api.execute.mockResolvedValueOnce(result({ action: 'move', succeeded: 0, failed: [{ path: '/a.txt', error: '目标目录为只读域' }], gids: [] }));
    expect(await tgt.execute('move', '/只读')).toBe(false);
    expect(tgt.state.phase).toBe('result');
    expect(tgt.state.message).toBe('目标目录为只读域');
    expect(tgt.state.result?.failed[0].path).toBe('/a.txt');
    expect(tgt.dismiss()).toBe(true);
  });

  it('execute 抛出后端错误（会话过期/账号错配/禁止）：进入 error，清理 token，可关闭后再接收', async () => {
    const api = targetApi();
    api.claim.mockResolvedValue(claimResult());
    const tgt = createDragTarget(api, () => 0);
    tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 2, hasDir: true, ttlMs: 30_000 });
    await tgt.enterZone();
    api.execute.mockRejectedValueOnce('ERR_CROSS_WINDOW_SESSION_GONE:拖拽会话已过期或已被使用');
    expect(await tgt.execute('download', null)).toBe(false);
    expect(tgt.state.phase).toBe('error');
    expect(tgt.state.message).toBe('拖拽会话已过期或已被使用');
    expect(tgt.state.error).toBe('拖拽会话已过期或已被使用');
    expect(tgt.state.sessionId).toBeNull();
    expect(tgt.state.claimToken).toBeNull();
    expect(tgt.state.result).toBeNull();
    // 终态不可再次执行。
    expect(await tgt.execute('download', null)).toBe(false);
    expect(api.execute).toHaveBeenCalledTimes(1);
    expect(tgt.dismiss()).toBe(true);

    // 另一个错误：账号错配。
    api.claim.mockResolvedValue(claimResult('tok-9'));
    tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 2, hasDir: true, ttlMs: 30_000 });
    await tgt.enterZone();
    api.execute.mockRejectedValueOnce('ERR_CROSS_WINDOW_ACCOUNT:窗口账号与源会话不一致，请重新拖拽');
    expect(await tgt.execute('download', null)).toBe(false);
    expect(tgt.state.phase).toBe('error');
    expect(tgt.state.message).toBe('窗口账号与源会话不一致，请重新拖拽');
  });

  it('TTL：待接收/领取中/已领取阶段到期都会回到 idle 并提示；executing/result 不受 tick 影响', async () => {
    const api = targetApi();
    let now = 10_000;
    const tgt = createDragTarget(api, () => now);

    // available 到期
    tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 2, hasDir: true, ttlMs: 30_000 });
    now = 25_000;
    expect(tgt.tick(25_000)).toBe(15_000);
    expect(tgt.state.phase).toBe('available');
    now = 40_000;
    expect(tgt.tick(40_000)).toBe(0);
    expect(tgt.state.phase).toBe('idle');
    expect(tgt.state.sessionId).toBeNull();
    expect(tgt.state.message).toContain('已过期');
    // idle 下 tick 无副作用。
    expect(tgt.tick(50_000)).toBe(0);

    // claiming 中途到期：旧的 claim 结果到达时归还令牌。
    api.claim.mockResolvedValue(claimResult('tok-late'));
    api.release.mockResolvedValue(undefined);
    now = 0;
    tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 2, hasDir: true, ttlMs: 1000 });
    const p = tgt.enterZone();
    expect(tgt.state.phase).toBe('claiming');
    expect(tgt.tick(1000)).toBe(0);
    expect(tgt.state.phase).toBe('idle');
    expect(await p).toBe(false);
    await new Promise((r) => setTimeout(r, 0));
    expect(api.release).toHaveBeenCalledWith('sess-1', 'tok-late');
    expect(tgt.state.phase).toBe('idle');

    // claimed 到期：令牌失效回到 idle。
    // 领取后过期时间以 claim 返回的 ttlMs 为准。
    api.claim.mockResolvedValue({ ...claimResult('tok-2'), ttlMs: 1000 });
    now = 0;
    tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 2, hasDir: true, ttlMs: 1000 });
    await tgt.enterZone();
    expect(tgt.state.phase).toBe('claimed');
    expect(tgt.tick(400)).toBe(600);
    expect(tgt.state.phase).toBe('claimed');
    expect(tgt.tick(1001)).toBe(0);
    expect(tgt.state.phase).toBe('idle');
    expect(tgt.state.claimToken).toBeNull();
    expect(tgt.state.items).toEqual([]);
    expect(await tgt.execute('download', null)).toBe(false);

    // executing 期间 tick 不打断。
    api.claim.mockResolvedValue(claimResult('tok-3'));
    api.execute.mockResolvedValue(result());
    now = 0;
    tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 2, hasDir: true, ttlMs: 30_000 });
    await tgt.enterZone();
    const exec = tgt.execute('download', null);
    expect(tgt.state.phase).toBe('executing');
    expect(tgt.tick(999_999)).toBe(30_000);
    expect(tgt.state.phase).toBe('executing');
    expect(await exec).toBe(true);
    expect(tgt.state.phase).toBe('result');
  });

  it('onGone：源窗口取消/会话被清理时，待接收或已领取状态回到 idle 且清空数据；执行中忽略', async () => {
    const api = targetApi();
    const tgt = createDragTarget(api, () => 0);
    tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 2, hasDir: true, ttlMs: 30_000 });
    expect(tgt.onGone('other')).toBe(false);
    expect(tgt.state.phase).toBe('available');
    expect(tgt.onGone('sess-1')).toBe(true);
    expect(tgt.state.phase).toBe('idle');
    expect(tgt.state.sessionId).toBeNull();

    api.claim.mockResolvedValue(claimResult());
    tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 2, hasDir: true, ttlMs: 30_000 });
    await tgt.enterZone();
    expect(tgt.onGone('sess-1')).toBe(true);
    expect(tgt.state.phase).toBe('idle');
    expect(tgt.state.claimToken).toBeNull();
    expect(tgt.state.items).toEqual([]);
    expect(tgt.onGone('sess-1')).toBe(false);

    // executing 期间的 gone 不会打断进行中的动作/清空结果。
    const execDef = deferred<DragExecuteResult>();
    api.claim.mockResolvedValue(claimResult('tok-x'));
    api.execute.mockReturnValue(execDef.promise);
    tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 2, hasDir: true, ttlMs: 30_000 });
    await tgt.enterZone();
    const p = tgt.execute('copy', '/dst');
    expect(tgt.onGone('sess-1')).toBe(false);
    expect(tgt.state.phase).toBe('executing');
    execDef.resolve(result({ action: 'copy', gids: [] }));
    expect(await p).toBe(true);
    expect(tgt.state.phase).toBe('result');
    expect(tgt.state.message).toBe('已复制 2 项');
  });

  it('dismiss 仅在非活动阶段生效；reset 可强制清理', async () => {
    const api = targetApi();
    api.claim.mockResolvedValue(claimResult());
    const tgt = createDragTarget(api, () => 0);
    expect(tgt.dismiss()).toBe(true);
    tgt.onPending({ sessionId: 'sess-1', sourceWindow: 'main', itemCount: 2, hasDir: true, ttlMs: 30_000 });
    expect(tgt.dismiss()).toBe(false);
    await tgt.enterZone();
    expect(tgt.dismiss()).toBe(false);
    expect(tgt.state.phase).toBe('claimed');
    // reset 强制清理（组件卸载/测试）。
    tgt.reset();
    expect(tgt.state.phase).toBe('idle');
    expect(tgt.state.items).toEqual([]);
    expect(tgt.state.sessionId).toBeNull();
    expect(tgt.state.error).toBe('');
    // reset 后迟到的 claim 结果被丢弃并归还。
    const d = deferred<DragClaimResult>();
    api.claim.mockReturnValue(d.promise);
    api.release.mockClear();
    api.release.mockResolvedValue(undefined);
    tgt.onPending({ sessionId: 'sess-2', sourceWindow: 'main', itemCount: 1, hasDir: false, ttlMs: 5000 });
    const p = tgt.enterZone();
    tgt.reset();
    d.resolve({ sessionId: 'sess-2', sourceWindow: 'main', claimToken: 'tok-orphan', items: FILES_ONLY, ttlMs: 5000 });
    expect(await p).toBe(false);
    await new Promise((r) => setTimeout(r, 0));
    expect(api.release).toHaveBeenCalledWith('sess-2', 'tok-orphan');
    expect(tgt.state.phase).toBe('idle');
  });
});
