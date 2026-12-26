/**
 * F22-A 缩略图前端加载器：
 * - 仅对「有缩略图的图片文件」发起加载（目录、无缩略图、非白名单主机直接走现有文件类型图标）；
 * - 内存 LRU 层避免重复 invoke；in-flight 去重避免同一 key 并发重复请求；
 * - 限制并发（默认 4），配合组件可见性懒加载，不阻塞列表/排序/选择/滚动；
 * - `invalidateAll()` 递增代次：清空内存层，并让旧代次的在途响应不再写入内存；
 * - 视图状态 `createThumbnailView` 以请求序号忽略过期响应（条目更新/目录切换/组件卸载后）。
 */
import { ref, type Ref } from 'vue';
import { thumbnailsApi, type ThumbnailResult } from '../api/thumbnails';

export interface ThumbnailTarget {
  id: string;
  updated?: string;
  /** 云盘返回的缩略图 URL（https，白名单主机） */
  thumb?: string;
  isDir?: boolean;
}

export interface ThumbState {
  status: 'idle' | 'loading' | 'loaded' | 'error';
  dataUrl?: string;
  error?: string;
}

/** 与 Rust 端 ALLOWED_THUMBNAIL_HOST_SUFFIXES 保持一致；前端预筛避免无意义的 IPC。 */
export const ALLOWED_THUMBNAIL_HOST_SUFFIXES = ['139.com', '10086.cn'] as const;

export function isAllowedThumbnailHost(hostname: string): boolean {
  const host = hostname.toLowerCase().replace(/\.$/, '');
  return ALLOWED_THUMBNAIL_HOST_SUFFIXES.some((suffix) => host === suffix || host.endsWith(`.${suffix}`));
}

/** 是否是值得加载缩略图的条目：非目录、有 thumb、HTTPS 且主机在白名单内。 */
export function isEligibleThumbnail(item: Pick<ThumbnailTarget, 'id' | 'thumb' | 'isDir'> | null | undefined): boolean {
  if (!item || item.isDir || !item.thumb || !item.id) return false;
  try {
    const url = new URL(item.thumb);
    return url.protocol === 'https:' && isAllowedThumbnailHost(url.hostname);
  } catch {
    return false;
  }
}

/** 内存缓存 key：fileId + updatedAt + 完整 URL（URL 内容参与键，签名 URL 变更不会误用旧图）。 */
export function thumbKey(item: Pick<ThumbnailTarget, 'id' | 'updated' | 'thumb'>): string {
  return `${item.id}\u0000${item.updated || ''}\u0000${item.thumb || ''}`;
}

interface MemoryEntry {
  result: ThumbnailResult;
  /** 估算占用：data URL 字符数（base64 约为字节数 4/3，足够用于内存上限控制） */
  cost: number;
}

export class ThumbnailMemoryCache {
  private map = new Map<string, MemoryEntry>();
  private cost = 0;

  constructor(
    private readonly maxEntries = 200,
    private readonly maxBytes = 32 * 1024 * 1024,
  ) {}

  get size(): number {
    return this.map.size;
  }

  get bytes(): number {
    return this.cost;
  }

  /** 命中时刷新 LRU 顺序。 */
  get(key: string): ThumbnailResult | undefined {
    const hit = this.map.get(key);
    if (!hit) return undefined;
    this.map.delete(key);
    this.map.set(key, hit);
    return hit.result;
  }

  peek(key: string): ThumbnailResult | undefined {
    return this.map.get(key)?.result;
  }

  set(key: string, result: ThumbnailResult): void {
    const cost = result.dataUrl.length + 64;
    if (this.maxEntries <= 0 || cost > this.maxBytes) return;
    const prev = this.map.get(key);
    if (prev) {
      this.cost -= prev.cost;
      this.map.delete(key);
    }
    this.map.set(key, { result, cost });
    this.cost += cost;
    this.evict();
  }

  private evict(): void {
    while (this.map.size > this.maxEntries || this.cost > this.maxBytes) {
      const oldest = this.map.keys().next();
      if (oldest.done) break;
      const entry = this.map.get(oldest.value);
      this.map.delete(oldest.value);
      if (entry) this.cost -= entry.cost;
    }
  }

  clear(): void {
    this.map.clear();
    this.cost = 0;
  }
}

export interface ThumbnailLoaderDeps {
  fetch: (req: { fileId: string; updated: string; url: string }) => Promise<ThumbnailResult>;
  maxEntries?: number;
  maxBytes?: number;
  maxConcurrent?: number;
}

export interface ThumbnailLoader {
  readonly memory: ThumbnailMemoryCache;
  load(item: Pick<ThumbnailTarget, 'id' | 'updated' | 'thumb'>): Promise<ThumbnailResult>;
  /** 当前代次（仅测试/调试） */
  epoch(): number;
  /** 清空内存层并递增代次：在途旧响应不会写入内存；新的请求会重新 invoke。 */
  invalidateAll(): void;
}

export function createThumbnailLoader(deps: ThumbnailLoaderDeps): ThumbnailLoader {
  const memory = new ThumbnailMemoryCache(deps.maxEntries ?? 200, deps.maxBytes ?? 32 * 1024 * 1024);
  const maxConcurrent = Math.max(1, deps.maxConcurrent ?? 4);
  const inflight = new Map<string, Promise<ThumbnailResult>>();
  let active = 0;
  let generation = 0;
  const waiters: (() => void)[] = [];

  function acquire(): Promise<void> {
    if (active < maxConcurrent) {
      active += 1;
      return Promise.resolve();
    }
    return new Promise<void>((resolve) => {
      waiters.push(() => {
        active += 1;
        resolve();
      });
    });
  }

  function release(): void {
    active -= 1;
    const next = waiters.shift();
    if (next) next();
  }

  async function runFetch(req: { fileId: string; updated: string; url: string }): Promise<ThumbnailResult> {
    await acquire();
    try {
      return await deps.fetch(req);
    } finally {
      release();
    }
  }

  function load(item: Pick<ThumbnailTarget, 'id' | 'updated' | 'thumb'>): Promise<ThumbnailResult> {
    const key = thumbKey(item);
    const cached = memory.get(key);
    if (cached) return Promise.resolve(cached);
    const existing = inflight.get(key);
    if (existing) return existing;
    const startedGen = generation;
    let p: Promise<ThumbnailResult>;
    p = runFetch({ fileId: item.id, updated: item.updated || '', url: item.thumb || '' })
      .then((res) => {
        // 仅当响应仍属于当前代次时才写入内存；过期响应直接丢弃（调用方按序号忽略）。
        if (startedGen === generation) memory.set(key, res);
        return res;
      })
      .finally(() => {
        if (inflight.get(key) === p) inflight.delete(key);
      });
    inflight.set(key, p);
    return p;
  }

  return {
    memory,
    load,
    epoch: () => generation,
    invalidateAll() {
      generation += 1;
      inflight.clear();
      memory.clear();
    },
  };
}

/** 全局单例：FileThumbnail 组件共享，避免每个组件各自重复请求。 */
export const thumbnailLoader: ThumbnailLoader = createThumbnailLoader({
  fetch: (req) => thumbnailsApi.get(req.fileId, req.updated, req.url),
});

export interface ThumbnailView {
  state: Ref<ThumbState>;
  /**
   * 为条目加载缩略图：不可用条目保持 idle（显示现有类型图标）；
   * 同一 key 在 loading/loaded 状态下的重复调用不会再次 invoke；过期响应被忽略。
   */
  load(item: ThumbnailTarget): Promise<void>;
  /** 条目变化/卸载：使此前所有未完成的请求结果失效，并回到 idle。 */
  reset(): void;
}

export function createThumbnailView(
  loader: ThumbnailLoader,
  eligible: (item: ThumbnailTarget) => boolean = isEligibleThumbnail,
): ThumbnailView {
  const state = ref<ThumbState>({ status: 'idle' });
  let seq = 0;
  let currentKey: string | null = null;

  async function load(item: ThumbnailTarget): Promise<void> {
    if (!eligible(item)) {
      seq += 1;
      currentKey = null;
      state.value = { status: 'idle' };
      return;
    }
    const key = thumbKey(item);
    if (key === currentKey && (state.value.status === 'loading' || state.value.status === 'loaded')) return;
    currentKey = key;
    const mySeq = ++seq;
    const cached = loader.memory.peek(key);
    if (cached) {
      state.value = { status: 'loaded', dataUrl: cached.dataUrl };
      return;
    }
    state.value = { status: 'loading' };
    try {
      const res = await loader.load(item);
      if (mySeq !== seq) return; // 过期响应：条目已更新/目录已切换/组件已卸载
      state.value = { status: 'loaded', dataUrl: res.dataUrl };
    } catch (e) {
      if (mySeq !== seq) return;
      const msg = typeof e === 'string' ? e : e instanceof Error ? e.message : String(e);
      state.value = { status: 'error', error: msg };
    }
  }

  function reset(): void {
    seq += 1;
    currentKey = null;
    state.value = { status: 'idle' };
  }

  return { state, load, reset };
}
