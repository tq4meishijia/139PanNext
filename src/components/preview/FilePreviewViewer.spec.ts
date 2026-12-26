import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import type { FileItem } from '../../types/api';
import type { PreviewInfo } from '../../api/preview';
import FilePreviewViewer from './FilePreviewViewer.vue';
import { usePreviewStore } from '../../stores/preview';

vi.mock('../../api/client', () => ({
  invokeCmd: vi.fn(),
  listenSafe: vi.fn(async () => () => undefined),
  pickDirectory: vi.fn(),
  pickUploadFiles: vi.fn(async () => []),
  pickUploadFolders: vi.fn(async () => []),
  copyText: vi.fn(),
  openExternal: vi.fn(async () => undefined),
}));

vi.mock('../../api/preview', () => ({
  previewApi: { get: vi.fn() },
}));

import { previewApi } from '../../api/preview';

const getMock = previewApi.get as unknown as ReturnType<typeof vi.fn>;
const flush = () => new Promise<void>((r) => setTimeout(r, 0));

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

function info(over: Partial<PreviewInfo>): PreviewInfo {
  return { kind: 'image', mode: 'url', name: 'photo.png', size: 2048, ...over } as PreviewInfo;
}

async function renderViewer(): Promise<string> {
  return renderToString(createSSRApp(FilePreviewViewer));
}

async function openWith(p: PreviewInfo, over: Partial<FileItem> = {}): Promise<void> {
  getMock.mockResolvedValueOnce(p);
  usePreviewStore().open(file({ name: p.name, size: p.size, ...over }), 'personal_new');
  await flush();
}

describe('FilePreviewViewer rendering', () => {
  const store = usePreviewStore();

  beforeEach(() => {
    store.close();
    getMock.mockReset();
  });

  it('renders nothing when closed', async () => {
    const html = await renderViewer();
    expect(html).not.toContain('preview-viewer');
    expect(html).not.toContain('role="dialog"');
  });

  it('renders a modal dialog with loading state and close button while fetching', async () => {
    getMock.mockReturnValue(new Promise(() => undefined));
    store.open(file({ name: 'photo.png', size: 2048 }), 'personal_new');
    const html = await renderViewer();

    expect(html).toContain('data-testid="preview-viewer"');
    expect(html).toContain('role="dialog"');
    expect(html).toContain('aria-modal="true"');
    expect(html).toContain('文件预览：photo.png');
    expect(html).toContain('data-testid="preview-loading"');
    expect(html).toContain('data-testid="preview-close"');
    expect(html).toContain('aria-label="关闭预览（Esc）"');
    expect(html).toContain('2.0 KB');
    expect(html).not.toContain('preview-image-el');
  });

  it('renders image preview with zoom controls and safe img src', async () => {
    const url = 'https://cdn.cmecloud.cn/preview.png?sign=abc';
    await openWith(info({ kind: 'image', mode: 'url', url, name: 'photo.png' }));
    const html = await renderViewer();

    expect(html).toContain('data-testid="preview-image"');
    expect(html).toContain('data-testid="preview-image-el"');
    expect(html).toContain(`src="${url}"`);
    expect(html).toContain('alt="photo.png"');
    expect(html).toContain('data-testid="preview-zoom-in"');
    expect(html).toContain('data-testid="preview-zoom-out"');
    expect(html).toContain('data-testid="preview-zoom-fit"');
    expect(html).toContain('data-testid="preview-zoom-actual"');
    expect(html).toContain('data-testid="preview-zoom-value"');
    expect(html).toContain('data-testid="preview-kind"');
    expect(html).toContain('图片');
    expect(html).not.toContain('preview-audio-el');
    expect(html).not.toContain('preview-video-el');
    expect(html).not.toContain('preview-pdf-frame');
  });

  it('renders audio preview with native controls', async () => {
    const url = 'https://cdn.cmecloud.cn/song.mp3?sign=abc';
    await openWith(info({ kind: 'audio', mode: 'url', url, name: 'song.mp3' }));
    const html = await renderViewer();

    expect(html).toContain('data-testid="preview-audio"');
    expect(html).toContain('data-testid="preview-audio-el"');
    expect(html).toContain('<audio');
    expect(html).toContain('controls');
    expect(html).toContain(`src="${url}"`);
    expect(html).toContain('音频');
    expect(html).not.toContain('preview-image-el');
  });

  it('renders video preview with native controls', async () => {
    const url = 'https://cdn.cmecloud.cn/clip.mp4?sign=abc';
    await openWith(info({ kind: 'video', mode: 'url', url, name: 'clip.mp4' }));
    const html = await renderViewer();

    expect(html).toContain('data-testid="preview-video"');
    expect(html).toContain('data-testid="preview-video-el"');
    expect(html).toContain('<video');
    expect(html).toContain('controls');
    expect(html).toContain('playsinline');
    expect(html).toContain(`src="${url}"`);
    expect(html).toContain('视频');
  });

  it('renders an iframe for pdf and an explicit open-in-browser fallback', async () => {
    const url = 'https://cdn.cmecloud.cn/manual.pdf?sign=abc';
    await openWith(info({ kind: 'pdf', mode: 'url', url, name: 'manual.pdf' }));
    const html = await renderViewer();

    expect(html).toContain('data-testid="preview-pdf"');
    expect(html).toContain('data-testid="preview-pdf-frame"');
    expect(html).toContain('<iframe');
    expect(html).toContain(`src="${url}"`);
    expect(html).toContain('data-testid="preview-open-external"');
    expect(html).toContain('用系统浏览器打开');
    expect(html).toContain('PDF 文档');
  });

  it('renders text inside a pre as escaped text (no HTML injection)', async () => {
    const payload = '<script>window.__pwned=1</script>\n<img src=x onerror=alert(1)>\n你好\n';
    await openWith(info({ kind: 'text', mode: 'text', text: payload, name: 'notes.html', size: 1024 }));
    const html = await renderViewer();

    expect(html).toContain('data-testid="preview-text-view"');
    expect(html).toContain('data-testid="preview-text"');
    expect(html).toContain('<pre');
    expect(html).not.toContain('<script>window.__pwned');
    expect(html).not.toContain('<img src=x');
    expect(html).toContain('&lt;script&gt;window.__pwned=1&lt;/script&gt;');
    expect(html).toContain('&lt;img src=x onerror=alert(1)&gt;');
    expect(html).toContain('你好');
    expect(html).not.toContain('data-testid="preview-text-truncated"');
    expect(html).not.toContain('data-testid="preview-text-lossy"');
    expect(html).toContain('文本');
  });

  it('shows truncation and encoding-loss notices for large or non-utf8 text', async () => {
    await openWith(
      info({
        kind: 'text',
        mode: 'text',
        text: 'abc partially shown',
        truncated: true,
        maxBytes: 524288,
        encoding: 'utf-8-lossy',
        lossy: true,
        name: 'big.log',
        size: 5 * 1024 * 1024,
      }),
    );
    const html = await renderViewer();

    expect(html).toContain('data-testid="preview-text-truncated"');
    expect(html).toContain('仅显示前 512 KB 内容');
    expect(html).toContain('data-testid="preview-text-lossy"');
    expect(html).toContain('U+FFFD');
    expect(html).toContain('partially shown');
  });

  it('shows a friendly unsupported notice for Office/WPS files without ever faking a preview', async () => {
    const reason = 'Office/WPS 等文档暂不支持应用内预览（官方预览接口尚未验证），请下载后使用本地 Office/WPS 打开。';
    await openWith(info({ kind: 'office', mode: 'none', reason, name: 'report.docx', size: 4096 }));
    const html = await renderViewer();

    expect(html).toContain('data-testid="preview-unsupported"');
    expect(html).toContain('暂不支持应用内预览');
    expect(html).toContain(reason);
    expect(html).toContain('Office / WPS 文档');
    expect(html).toContain('data-testid="preview-download-unsupported"');
    expect(html).not.toContain('<iframe');
    expect(html).not.toContain('<img');
    expect(html).not.toContain('preview-image-el');
    expect(html).not.toContain('preview-pdf-frame');
  });

  it('shows unsupported notice for unknown/binary extensions and oversize media', async () => {
    await openWith(info({ kind: 'unsupported', mode: 'none', reason: '该格式暂不支持应用内预览，请下载后使用本地应用打开。', name: 'archive.7z' }));
    let html = await renderViewer();
    expect(html).toContain('preview-unsupported');
    expect(html).toContain('archive.7z');
    expect(html).toContain('该格式暂不支持应用内预览');

    store.close();
    await openWith(info({ kind: 'video', mode: 'none', reason: '文件较大（3 GB），暂不建议应用内预览，请下载后查看。', name: 'huge.mp4', size: 3 * 1024 ** 3 }));
    html = await renderViewer();
    expect(html).toContain('preview-unsupported');
    expect(html).toContain('文件较大（3 GB）');
    expect(html).not.toContain('<video');
  });

  it('renders an error state with message and retry button', async () => {
    getMock.mockRejectedValueOnce('ERR_NOT_FOUND:文件不存在或已删除');
    store.open(file({ name: 'gone.png' }), 'personal_new');
    await flush();
    const html = await renderViewer();

    expect(html).toContain('data-testid="preview-error"');
    expect(html).toContain('role="alert"');
    expect(html).toContain('文件不存在或已删除');
    expect(html).toContain('data-testid="preview-retry"');
    expect(html).toContain('重试');
    expect(html).toContain('data-testid="preview-download-fallback"');
    expect(html).toContain('data-testid="preview-name"');
    expect(html).not.toContain('preview-loading');
  });

  it('renders nothing again after close', async () => {
    await openWith(info({ kind: 'image', mode: 'url', url: 'https://cdn.cmecloud.cn/a.png' }));
    expect(await renderViewer()).toContain('preview-image-el');
    store.close();
    const html = await renderViewer();
    expect(html).not.toContain('preview-viewer');
    expect(html).not.toContain('preview-image-el');
  });
});
