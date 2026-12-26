import { describe, expect, it, vi } from 'vitest';
import type { ThumbnailResult } from '../api/thumbnails';
import {
  ALLOWED_THUMBNAIL_HOST_SUFFIXES,
  ThumbnailMemoryCache,
  createThumbnailLoader,
  createThumbnailView,
  isAllowedThumbnailHost,
  isEligibleThumbnail,
  thumbKey,
  type ThumbnailTarget,
} from './thumbnailLoader';

function result(tag: string): ThumbnailResult {
  return { dataUrl: `data:image/png;base64,${tag}`, mimeType: 'image/png', bytes: tag.length, cacheHit: false };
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

const tick = () => new Promise<void>((r) => setTimeout(r, 0));

const thumb = 'https://thumb.139.com/pic/abc.jpg?sign=1';
const item = (over: Partial<ThumbnailTarget> = {}): ThumbnailTarget => ({
  id: 'file-1',
  updated: '2026-01-01T00:00:00Z',
  thumb,
  isDir: false,
  ...over,
});

describe('F22 thumbnail 资格与 URL 白名单', () => {
  it('只接受 139.com / 10086.cn 及其子域（HTTPS）', () => {
    expect([...ALLOWED_THUMBNAIL_HOST_SUFFIXES]).toEqual(['139.com', '10086.cn']);
    expect(isAllowedThumbnailHost('139.com')).toBe(true);
    expect(isAllowedThumbnailHost('thumb.139.com')).toBe(true);
    expect(isAllowedThumbnailHost('THUMB.139.com.')).toBe(true);
    expect(isAllowedThumbnailHost('a.b.10086.cn')).toBe(true);
    for (const bad of [
      'evil139.com',
      '139.com.evil.example',
      'thumb.139.com.evil.example',
      'image.10086.cn.attacker.test',
      'localhost',
      '127.0.0.1',
      '',
    ]) {
      expect(isAllowedThumbnailHost(bad), bad).toBe(false);
    }
  });

  it('目录、无 thumb、非 https、白名单外主机与坏 URL 均不合格', () => {
    expect(isEligibleThumbnail(item())).toBe(true);
    expect(isEligibleThumbnail({ id: 'a', thumb: 'https://139.com/x.png', isDir: false })).toBe(true);
    expect(isEligibleThumbnail(item({ isDir: true }))).toBe(false);
    expect(isEligibleThumbnail(item({ thumb: undefined }))).toBe(false);
    expect(isEligibleThumbnail(item({ thumb: '' }))).toBe(false);
    expect(isEligibleThumbnail(item({ id: '' }))).toBe(false);
    expect(isEligibleThumbnail(item({ thumb: 'http://thumb.139.com/pic.jpg' }))).toBe(false);
    expect(isEligibleThumbnail(item({ thumb: 'javascript:alert(1)' }))).toBe(false);
    expect(isEligibleThumbnail(item({ thumb: 'https://evil139.com/pic.jpg' }))).toBe(false);
    expect(isEligibleThumbnail(item({ thumb: 'https://thumb.139.com:8443/ok.jpg' }))).toBe(true);
    expect(isEligibleThumbnail(item({ thumb: 'not a url' }))).toBe(false);
    expect(isEligibleThumbnail(null)).toBe(false);
    expect(isEligibleThumbnail(undefined)).toBe(false);
  });

  it('key 同时包含 fileId、updatedAt 与完整 URL（签名变化不会复用旧图）', () => {
    const base = thumbKey({ id: 'f1', updated: 'u1', thumb: 'https://a.139.com/1.jpg?s=1' });
    expect(base).toBe(thumbKey({ id: 'f1', updated: 'u1', thumb: 'https://a.139.com/1.jpg?s=1' }));
    expect(base).not.toBe(thumbKey({ id: 'f1', updated: 'u1', thumb: 'https://a.139.com/1.jpg?s=2' }));
    expect(base).not.toBe(thumbKey({ id: 'f1', updated: 'u2', thumb: 'https://a.139.com/1.jpg?s=1' }));
    expect(base).not.toBe(thumbKey({ id: 'f2', updated: 'u1', thumb: 'https://a.139.com/1.jpg?s=1' }));
    // 字段拼接不可被文件名/分隔符混淆
    expect(thumbKey({ id: 'a|b', updated: 'c', thumb: 'd' })).not.toBe(thumbKey({ id: 'a', updated: 'b|c', thumb: 'd' }));
    // 缺失 updated 等价于空串
    expect(thumbKey({ id: 'f1', thumb: 'x' })).toBe(thumbKey({ id: 'f1', updated: '', thumb: 'x' }));
  });
});

describe('F22 ThumbnailMemoryCache 内存层 LRU', () => {
  it('按条目数淘汰最久未使用，get 会刷新热度，peek 不刷新', () => {
    const cache = new ThumbnailMemoryCache(2, 1024 * 1024);
    cache.set('a', result('a'));
    cache.set('b', result('b'));
    expect(cache.get('a')).toBeTruthy(); // a 变为最新
    cache.peek('b'); // peek 不刷新，b 仍是最旧
    cache.set('c', result('c'));
    expect(cache.peek('a')).toBeTruthy();
    expect(cache.peek('b')).toBeUndefined();
    expect(cache.peek('c')).toBeTruthy();
    expect(cache.size).toBe(2);
    expect(cache.get('missing')).toBeUndefined();
  });

  it('覆盖同一 key 不重复计费；超字节上限的条目不写入', () => {
    const cache = new ThumbnailMemoryCache(10, 500);
    cache.set('a', result('a'));
    const bytes1 = cache.bytes;
    cache.set('a', result('a2'));
    expect(cache.size).toBe(1);
    expect(cache.bytes).toBeGreaterThan(0);
    expect(cache.bytes).toBeLessThanOrEqual(500);
    expect(cache.peek('a')?.dataUrl.endsWith('a2')).toBe(true);
    const huge = 'x'.repeat(1000);
    cache.set('huge', result(huge));
    expect(cache.peek('huge')).toBeUndefined();
    expect(cache.size).toBe(1);
    expect(bytes1).toBeGreaterThan(0);
  });

  it('按字节预算淘汰（cost = dataUrl 长度 + 64）', () => {
    const tag = 'z'.repeat(200);
    // cost = dataUrl.length + 64；dataUrl 前缀 "data:image/png;base64," 长 22
    const itemCost = 'data:image/png;base64,'.length + tag.length + 64;
    const cache = new ThumbnailMemoryCache(10, itemCost * 2 + 10);
    cache.set('a', result(tag));
    cache.set('b', result(tag));
    cache.set('c', result(tag));
    expect(cache.size).toBe(2);
    expect(cache.peek('a')).toBeUndefined();
    expect(cache.peek('b')).toBeTruthy();
    expect(cache.peek('c')).toBeTruthy();
    expect(cache.bytes).toBe(itemCost * 2);
    cache.clear();
    expect(cache.size).toBe(0);
    expect(cache.bytes).toBe(0);
  });
});

describe('F22 createThumbnailLoader 请求层', () => {
  it('相同 key 并发请求去重；完成后命中内存不再 fetch', async () => {
    const d = deferred<ThumbnailResult>();
    const fetch = vi.fn(() => d.promise);
    const loader = createThumbnailLoader({ fetch });
    const a = item();
    const p1 = loader.load(a);
    const p2 = loader.load({ ...a });
    const p3 = loader.load({ ...a, updated: 'changed' }); // 不同 key 才发新请求
    await tick(); // fetch 在信号量 acquire 之后才真正调用
    expect(fetch).toHaveBeenCalledTimes(2);
    expect(fetch).toHaveBeenNthCalledWith(1, { fileId: 'file-1', updated: a.updated, url: thumb });
    d.resolve(result('png'));
    await expect(p1).resolves.toMatchObject({ dataUrl: 'data:image/png;base64,png' });
    await expect(p2).resolves.toBe(await p1);
    expect(loader.memory.peek(thumbKey(a))).toBeTruthy();
    const before = fetch.mock.calls.length;
    await expect(loader.load(a)).resolves.toMatchObject({ dataUrl: 'data:image/png;base64,png' });
    expect(fetch).toHaveBeenCalledTimes(before);
    void p3;
  });

  it('失败不写入内存缓存，下一次会重试', async () => {
    const fetch = vi.fn().mockRejectedValueOnce(new Error('boom')).mockResolvedValueOnce(result('ok'));
    const loader = createThumbnailLoader({ fetch });
    const a = item();
    await expect(loader.load(a)).rejects.toThrow('boom');
    expect(loader.memory.peek(thumbKey(a))).toBeUndefined();
    await expect(loader.load(a)).resolves.toMatchObject({ dataUrl: 'data:image/png;base64,ok' });
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it('并发上限 maxConcurrent 生效，排队者在释放后开始', async () => {
    const pending: Array<ReturnType<typeof deferred<ThumbnailResult>>> = [];
    const fetch = vi.fn(() => {
      const d = deferred<ThumbnailResult>();
      pending.push(d);
      return d.promise;
    });
    const loader = createThumbnailLoader({ fetch, maxConcurrent: 2 });
    const p1 = loader.load(item({ id: '1' }));
    const p2 = loader.load(item({ id: '2' }));
    const p3 = loader.load(item({ id: '3' }));
    const p4 = loader.load(item({ id: '4' }));
    await tick();
    expect(fetch).toHaveBeenCalledTimes(2);
    pending[0].resolve(result('1'));
    await p1;
    await tick();
    expect(fetch).toHaveBeenCalledTimes(3);
    pending[1].resolve(result('2'));
    pending[2].resolve(result('3'));
    await Promise.all([p2, p3]);
    await tick();
    expect(fetch).toHaveBeenCalledTimes(4);
    pending[3].resolve(result('4'));
    await p4;
    expect(loader.memory.size).toBe(4);
  });

  it('invalidateAll 清除内存并丢弃代次之前的在途响应，新请求重新 fetch', async () => {
    const first = deferred<ThumbnailResult>();
    const second = deferred<ThumbnailResult>();
    const fetch = vi.fn().mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    const loader = createThumbnailLoader({ fetch });
    const a = item();
    const p1 = loader.load(a);
    const epochBefore = loader.epoch();
    loader.invalidateAll();
    expect(loader.epoch()).toBeGreaterThan(epochBefore);
    const p2 = loader.load(a);
    await tick();
    expect(fetch).toHaveBeenCalledTimes(2);
    first.resolve(result('stale'));
    await p1;
    // 迟到的旧代次响应不得写回内存
    expect(loader.memory.peek(thumbKey(a))).toBeUndefined();
    second.resolve(result('fresh'));
    await p2;
    expect(loader.memory.peek(thumbKey(a))?.dataUrl).toBe('data:image/png;base64,fresh');
  });
});

describe('F22 createThumbnailView 视图状态机', () => {
  it('loading → loaded，成功展示 dataUrl；重复 load 不产生第二次 invoke', async () => {
    const d = deferred<ThumbnailResult>();
    const fetch = vi.fn(() => d.promise);
    const loader = createThumbnailLoader({ fetch });
    const view = createThumbnailView(loader);
    const a = item();
    expect(view.state.value.status).toBe('idle');
    const p1 = view.load(a);
    expect(view.state.value.status).toBe('loading');
    // 加载中重复 load：同 key 已在内存/在途，直接复用，不再发起 invoke
    await view.load({ ...a });
    await tick();
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(view.state.value.status).toBe('loading');
    d.resolve(result('abc'));
    await p1;
    expect(view.state.value).toEqual({ status: 'loaded', dataUrl: 'data:image/png;base64,abc' });
    expect(fetch).toHaveBeenCalledTimes(1);
    // 已加载后重复 load 直接返回，不重新 invoke
    await view.load(a);
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(view.state.value.status).toBe('loaded');
  });

  it('失败进入 error（由组件降级显示文件类型图标），错误信息可读', async () => {
    const fetch = vi.fn().mockRejectedValueOnce('云端缩略图下载失败').mockRejectedValueOnce(new Error('网络超时'));
    const loader = createThumbnailLoader({ fetch });
    const view = createThumbnailView(loader);
    const a = item();
    await view.load(a);
    expect(view.state.value).toEqual({ status: 'error', error: '云端缩略图下载失败' });
    // 失败状态不属于 loading/loaded，再次 load 会重试
    await view.load(a);
    expect(view.state.value).toEqual({ status: 'error', error: '网络超时' });
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it('空/非图片/目录条目保持 idle 不 invoke', async () => {
    const fetch = vi.fn();
    const loader = createThumbnailLoader({ fetch });
    const view = createThumbnailView(loader);
    await view.load(item({ isDir: true }));
    expect(view.state.value.status).toBe('idle');
    await view.load(item({ thumb: undefined }));
    expect(view.state.value.status).toBe('idle');
    await view.load(item({ thumb: 'https://evil.example/x.png' }));
    expect(view.state.value.status).toBe('idle');
    expect(fetch).not.toHaveBeenCalled();
  });

  it('过期响应被忽略：文件更新/目录切换后旧请求失败或成功都不覆盖新状态', async () => {
    const oldReq = deferred<ThumbnailResult>();
    const staleReq = deferred<ThumbnailResult>();
    const freshReq = deferred<ThumbnailResult>();
    const fetch = vi
      .fn()
      .mockReturnValueOnce(oldReq.promise)
      .mockReturnValueOnce(staleReq.promise)
      .mockReturnValueOnce(freshReq.promise);
    const loader = createThumbnailLoader({ fetch });
    const view = createThumbnailView(loader);
    const pOld = view.load(item({ id: 'old', updated: '1' }));
    await tick();
    // 切换目录：reset 回到 idle
    view.reset();
    expect(view.state.value.status).toBe('idle');
    oldReq.resolve(result('old'));
    await pOld;
    expect(view.state.value.status).toBe('idle');

    // 旧条目（key old|3）请求先发给 Rust、尚未返回；随后用户切到新条目（key new|2）
    const pStale = view.load(item({ id: 'old', updated: '3' }));
    const pNew = view.load(item({ id: 'new', updated: '2' }));
    await tick();
    expect(fetch).toHaveBeenCalledTimes(3);
    expect(view.state.value.status).toBe('loading');
    // 新条目先返回 → 展示新图
    freshReq.resolve(result('fresh'));
    await pNew;
    expect(view.state.value).toEqual({ status: 'loaded', dataUrl: 'data:image/png;base64,fresh' });
    // 旧条目响应迟到 → 被忽略，不得覆盖当前显示
    staleReq.resolve(result('stale'));
    await pStale;
    expect(view.state.value).toEqual({ status: 'loaded', dataUrl: 'data:image/png;base64,fresh' });
  });

  it('reset 后迟到的失败不写入 error 状态；新条目失败按自身代次记录', async () => {
    const oldReq = deferred<ThumbnailResult>();
    const newReq = deferred<ThumbnailResult>();
    const fetch = vi.fn().mockReturnValueOnce(oldReq.promise).mockReturnValueOnce(newReq.promise);
    const loader = createThumbnailLoader({ fetch });
    const view = createThumbnailView(loader);
    const pOld = view.load(item({ id: 'old' }));
    view.reset();
    oldReq.reject(new Error('late failure'));
    await pOld;
    expect(view.state.value.status).toBe('idle');

    const pNew = view.load(item({ id: 'new' }));
    newReq.reject(new Error('新条目失败'));
    await pNew;
    expect(view.state.value).toEqual({ status: 'error', error: '新条目失败' });
  });

  it('回到之前加载过的条目时直接命中内存层，不再次 invoke（列表↔网格切换）', async () => {
    const fetch = vi.fn().mockResolvedValue(result('once'));
    const loader = createThumbnailLoader({ fetch });
    const view = createThumbnailView(loader);
    const a = item();
    await view.load(a);
    view.reset();
    expect(view.state.value.status).toBe('idle');
    await view.load(a);
    expect(view.state.value).toEqual({ status: 'loaded', dataUrl: 'data:image/png;base64,once' });
    expect(fetch).toHaveBeenCalledTimes(1);
  });
});
