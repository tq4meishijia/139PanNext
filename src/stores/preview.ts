import { reactive } from 'vue';
import type { FileItem, StorageDomain } from '../types/api';
import { previewApi, type PreviewInfo, type PreviewKind, type PreviewMode } from '../api/preview';
import { parseIpcError } from '../utils/error';

export interface PreviewViewerState {
  open: boolean;
  item: FileItem | null;
  domain: StorageDomain | null;
  loading: boolean;
  error: string;
  info: PreviewInfo | null;
  /** 每次打开 / 重试 / 关闭都会自增，用于丢弃过期响应（例如关闭后才回来的请求）。 */
  token: number;
}

/** 由状态推导出查看器应渲染的分支（纯函数，便于单测）。 */
export type PreviewView = 'closed' | 'loading' | 'error' | 'image' | 'audio' | 'video' | 'pdf' | 'text' | 'unavailable';

const KINDS: PreviewKind[] = ['image', 'audio', 'video', 'pdf', 'text', 'office', 'unsupported'];
const MODES: PreviewMode[] = ['url', 'text', 'none'];

export function previewViewOf(s: Pick<PreviewViewerState, 'open' | 'loading' | 'error' | 'info'>): PreviewView {
  if (!s.open) return 'closed';
  if (s.error) return 'error';
  if (s.loading || !s.info) return 'loading';
  const info = s.info;
  if (info.mode === 'none') return 'unavailable';
  if (info.mode === 'text') return info.kind === 'text' ? 'text' : 'unavailable';
  if (info.mode === 'url') {
    if (info.kind === 'image' || info.kind === 'audio' || info.kind === 'video' || info.kind === 'pdf') {
      return info.kind;
    }
    return 'unavailable';
  }
  return 'unavailable';
}

function validateInfo(info: unknown): { ok: true; value: PreviewInfo } | { ok: false; message: string } {
  if (!info || typeof info !== 'object') return { ok: false, message: '预览服务返回了无法识别的数据' };
  const i = info as Partial<PreviewInfo>;
  if (!KINDS.includes(i.kind as PreviewKind) || !MODES.includes(i.mode as PreviewMode)) {
    return { ok: false, message: '预览服务返回了无法识别的数据类型' };
  }
  if (i.mode === 'url' && (typeof i.url !== 'string' || !i.url)) {
    return { ok: false, message: '预览服务未返回可用的预览地址，请重试' };
  }
  if (i.mode === 'text' && typeof i.text !== 'string') {
    return { ok: false, message: '预览服务未返回文本内容，请重试' };
  }
  return { ok: true, value: i as PreviewInfo };
}

const state = reactive<PreviewViewerState>({
  open: false,
  item: null,
  domain: null,
  loading: false,
  error: '',
  info: null,
  token: 0,
});

export function usePreviewStore() {
  async function load(): Promise<void> {
    const item = state.item;
    if (!item) return;
    const token = ++state.token;
    state.loading = true;
    state.error = '';
    state.info = null;
    try {
      const raw = await previewApi.get(item, state.domain);
      if (token !== state.token || !state.open) return;
      const checked = validateInfo(raw);
      if (!checked.ok) {
        state.error = checked.message;
        return;
      }
      state.info = checked.value;
    } catch (e) {
      if (token !== state.token || !state.open) return;
      const parsed = parseIpcError(e);
      state.error = parsed.message || '加载预览失败，请重试';
    } finally {
      if (token === state.token) state.loading = false;
    }
  }

  /** 打开查看器并开始加载；文件夹或已关闭状态下为无操作。 */
  function open(item: FileItem, domain?: StorageDomain | null): void {
    if (item.isDir) return;
    state.open = true;
    state.item = item;
    state.domain = domain || null;
    state.info = null;
    state.error = '';
    state.loading = true;
    void load();
  }

  /** 重新请求当前文件的预览（手动重试，不再重复首次打开时的状态重置）。 */
  function retry(): void {
    if (!state.open || !state.item) return;
    void load();
  }

  /** 关闭查看器；自增 token 使仍在途的响应失效。 */
  function close(): void {
    state.token += 1;
    state.open = false;
    state.item = null;
    state.domain = null;
    state.loading = false;
    state.error = '';
    state.info = null;
  }

  return { state, open, retry, close };
}
