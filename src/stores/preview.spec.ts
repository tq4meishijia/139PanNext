import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { FileItem } from '../types/api';
import type { PreviewInfo } from '../api/preview';
import { previewViewOf, usePreviewStore, type PreviewViewerState } from './preview';

vi.mock('../api/preview', () => ({
  previewApi: { get: vi.fn() },
}));

import { previewApi } from '../api/preview';

const getMock = previewApi.get as unknown as ReturnType<typeof vi.fn>;

function file(over: Partial<FileItem> = {}): FileItem {
  return {
    id: 'f-1',
    name: 'photo.png',
    size: 2048,
    isDir: false,
    created: '',
    updated: '',
    thumb: '',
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

const flush = () => new Promise<void>((r) => setTimeout(r, 0));

const IMAGE: PreviewInfo = { kind: 'image', mode: 'url', name: 'photo.png', size: 2048, url: 'https://cdn.example.com/p.png?sig=1' };
const TEXT: PreviewInfo = {
  kind: 'text',
  mode: 'text',
  name: 'a.txt',
  size: 999999,
  text: 'hello\nworld',
  truncated: true,
  maxBytes: 524288,
  encoding: 'utf-8-lossy',
  lossy: true,
};

describe('preview store', () => {
  const store = usePreviewStore();

  beforeEach(() => {
    store.close();
    getMock.mockReset();
  });

  it('opens a file in loading state, then stores the preview info and view kind', async () => {
    const d = deferred<PreviewInfo>();
    getMock.mockReturnValue(d.promise);
    store.open(file(), 'personal_new');

    expect(store.state.open).toBe(true);
    expect(store.state.loading).toBe(true);
    expect(store.state.error).toBe('');
    expect(previewViewOf(store.state)).toBe('loading');
    expect(getMock).toHaveBeenCalledTimes(1);
    expect(getMock.mock.calls[0][0].name).toBe('photo.png');
    expect(getMock.mock.calls[0][1]).toBe('personal_new');

    d.resolve(IMAGE);
    await flush();

    expect(store.state.loading).toBe(false);
    expect(store.state.error).toBe('');
    expect(store.state.info).toEqual(IMAGE);
    expect(previewViewOf(store.state)).toBe('image');
  });

  it('ignores folders: nothing opens and no request is sent', () => {
    store.open(file({ isDir: true, name: 'dir' }), 'personal_new');
    expect(store.state.open).toBe(false);
    expect(getMock).not.toHaveBeenCalled();
  });

  it('maps an IPC error to a friendly message and can retry successfully', async () => {
    getMock.mockRejectedValueOnce('ERR_AUTH_EXPIRED:登录已过期，请重新登录');
    store.open(file(), 'personal_new');
    await flush();

    expect(store.state.open).toBe(true);
    expect(store.state.loading).toBe(false);
    expect(store.state.info).toBeNull();
    expect(store.state.error).toBe('登录已过期，请重新登录');
    expect(previewViewOf(store.state)).toBe('error');

    getMock.mockResolvedValueOnce(IMAGE);
    store.retry();
    expect(store.state.loading).toBe(true);
    expect(store.state.error).toBe('');
    await flush();

    expect(store.state.error).toBe('');
    expect(store.state.info).toEqual(IMAGE);
    expect(previewViewOf(store.state)).toBe('image');
    expect(getMock).toHaveBeenCalledTimes(2);
  });

  it('keeps only the newest response when retried while an older request is still pending', async () => {
    const first = deferred<PreviewInfo>();
    const second = deferred<PreviewInfo>();
    getMock.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);

    store.open(file(), 'personal_new');
    store.retry();

    second.resolve(IMAGE);
    await flush();
    expect(store.state.info?.kind).toBe('image');

    first.resolve(TEXT);
    await flush();
    expect(store.state.info?.kind).toBe('image');
    expect(store.state.loading).toBe(false);
  });

  it('drops a late response after close and resets all state', async () => {
    const d = deferred<PreviewInfo>();
    getMock.mockReturnValue(d.promise);
    store.open(file(), 'personal_new');
    store.close();

    expect(store.state.open).toBe(false);
    expect(store.state.item).toBeNull();
    expect(store.state.info).toBeNull();
    expect(store.state.loading).toBe(false);
    expect(previewViewOf(store.state)).toBe('closed');

    d.resolve(IMAGE);
    await flush();
    expect(store.state.open).toBe(false);
    expect(store.state.info).toBeNull();
    expect(store.state.error).toBe('');
    expect(store.state.loading).toBe(false);
  });

  it('ignores a late rejection after close', async () => {
    const d = deferred<PreviewInfo>();
    getMock.mockReturnValue(d.promise);
    store.open(file(), 'personal_new');
    store.close();
    d.reject('ERR_NETWORK:网络异常');
    await flush();
    expect(store.state.open).toBe(false);
    expect(store.state.error).toBe('');
  });

  it('opening another file switches to it and ignores the previous pending response', async () => {
    const first = deferred<PreviewInfo>();
    const second = deferred<PreviewInfo>();
    getMock.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);

    store.open(file({ name: 'a.png' }), 'personal_new');
    store.open(file({ id: 'f-2', name: 'b.txt' }), 'share');
    expect(store.state.item?.name).toBe('b.txt');
    expect(getMock.mock.calls[1][1]).toBe('share');

    second.resolve(TEXT);
    await flush();
    expect(store.state.info?.kind).toBe('text');

    first.resolve(IMAGE);
    await flush();
    expect(store.state.item?.name).toBe('b.txt');
    expect(store.state.info?.kind).toBe('text');
  });

  it('rejects malformed IPC payloads with a clear error', async () => {
    getMock.mockResolvedValueOnce(undefined);
    store.open(file(), 'personal_new');
    await flush();
    expect(store.state.error).toBe('预览服务返回了无法识别的数据');
    expect(store.state.loading).toBe(false);
    expect(previewViewOf(store.state)).toBe('error');

    getMock.mockResolvedValueOnce({ kind: 'image', mode: 'url', url: '' });
    store.retry();
    await flush();
    expect(store.state.error).toContain('未返回可用的预览地址');

    getMock.mockResolvedValueOnce({ kind: 'text', mode: 'text' });
    store.retry();
    await flush();
    expect(store.state.error).toContain('未返回文本内容');

    getMock.mockResolvedValueOnce({ kind: 'bogus', mode: 'url', url: 'https://x' });
    store.retry();
    await flush();
    expect(store.state.error).toContain('无法识别的数据类型');
    expect(store.state.loading).toBe(false);
  });

  it('preserves truncated/lossy text metadata', async () => {
    getMock.mockResolvedValueOnce(TEXT);
    store.open(file({ name: 'a.txt' }), 'personal_new');
    await flush();
    expect(store.state.info).toMatchObject({ truncated: true, lossy: true, maxBytes: 524288 });
    expect(previewViewOf(store.state)).toBe('text');
  });

  it('uses the default domain (null passed through) when omitted', async () => {
    getMock.mockResolvedValueOnce(IMAGE);
    store.open(file());
    await flush();
    expect(getMock.mock.calls[0][1]).toBeNull();
  });

  it('retry is a no-op when closed', async () => {
    store.retry();
    await flush();
    expect(getMock).not.toHaveBeenCalled();
  });
});

describe('previewViewOf', () => {
  const base = (info: Partial<PreviewInfo> | null, over: Partial<PreviewViewerState> = {}) =>
    previewViewOf({
      open: true,
      loading: false,
      error: '',
      info: info ? ({ name: 'x', size: 1, kind: 'unsupported', mode: 'none', ...info } as PreviewInfo) : null,
      ...over,
    });

  it('returns closed when not open, loading while pending, error on failure regardless of info', () => {
    expect(previewViewOf({ open: false, loading: false, error: '', info: null })).toBe('closed');
    expect(base(null, { loading: true })).toBe('loading');
    expect(base(null, { loading: true, error: 'boom' })).toBe('error');
    expect(base(null)).toBe('loading');
  });

  it.each([
    ['image', 'image'],
    ['audio', 'audio'],
    ['video', 'video'],
    ['pdf', 'pdf'],
  ] as const)('maps url mode %s to %s view', (kind, view) => {
    expect(base({ kind, mode: 'url', url: 'https://x.example/y' })).toBe(view);
  });

  it('maps text mode text to text view; text mode on other kinds is unavailable', () => {
    expect(base({ kind: 'text', mode: 'text', text: 'hi' })).toBe('text');
    expect(base({ kind: 'image', mode: 'text', text: 'hi' })).toBe('unavailable');
  });

  it('url mode on non-media kinds falls back to unavailable', () => {
    expect(base({ kind: 'office', mode: 'url', url: 'https://x.example/y' })).toBe('unavailable');
    expect(base({ kind: 'unsupported', mode: 'url', url: 'https://x.example/y' })).toBe('unavailable');
  });

  it('mode none is always unavailable (office, unknown, oversize media)', () => {
    expect(base({ kind: 'office', mode: 'none', reason: 'Office/WPS 等文档暂不支持应用内预览' })).toBe('unavailable');
    expect(base({ kind: 'unsupported', mode: 'none' })).toBe('unavailable');
    expect(base({ kind: 'image', mode: 'none', reason: '文件较大' })).toBe('unavailable');
  });
});
