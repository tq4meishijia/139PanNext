import { inflateSync } from 'node:zlib';
import { describe, expect, it, vi } from 'vitest';
import {
  ClipboardUploadError,
  MAX_SCREENSHOT_DIMENSION,
  MAX_SCREENSHOT_PIXELS,
  MAX_SCREENSHOT_PNG_BYTES,
  crc32,
  createClipboardScreenshotUploader,
  encodeRgbaToPng,
  toClipboardUploadError,
  uploadClipboardScreenshot,
  type ClipboardImageLike,
  type ClipboardUploadDeps,
  type ClipboardUploadResult,
} from './clipboardUpload';

function u8(hex: string): Uint8Array {
  return Uint8Array.from(hex.split(' ').map((h) => parseInt(h, 16)));
}

function ascii(s: string): number[] {
  return Array.from(s, (c) => c.charCodeAt(0));
}

/** 极简 PNG 解析：返回每个 chunk 的 type 与 data（仅供测试断言结构与像素）。 */
function parsePng(png: Uint8Array): Array<{ type: string; data: Uint8Array }> {
  const view = new DataView(png.buffer, png.byteOffset, png.byteLength);
  const chunks: Array<{ type: string; data: Uint8Array }> = [];
  let off = 8;
  while (off < png.length) {
    const len = view.getUint32(off, false);
    const type = String.fromCharCode(...png.subarray(off + 4, off + 8));
    const data = png.subarray(off + 8, off + 8 + len);
    const crcStored = view.getUint32(off + 8 + len, false);
    // 每个 chunk 的 CRC 都必须覆盖 type + data
    const crcInput = png.subarray(off + 4, off + 8 + len);
    expect(crc32(crcInput)).toBe(crcStored);
    chunks.push({ type, data });
    off += 12 + len;
  }
  expect(off).toBe(png.length);
  return chunks;
}

function makeImage(width: number, height: number, rgba: Uint8Array): ClipboardImageLike & { closed: boolean } {
  const img = {
    closed: false,
    size: async () => ({ width, height }),
    rgba: async () => rgba,
    close: async () => {
      img.closed = true;
    },
  };
  return img;
}

const successResult: ClipboardUploadResult = {
  taskId: 't-1',
  taskIds: ['t-1'],
  name: '139PanNext_截图_20261226_101010.png',
  remotePath: '/相册/截图',
  sizeBytes: 67,
};

describe('F22 encodeRgbaToPng', () => {
  it('crc32 标准测试向量', () => {
    expect(crc32(u8('31 32 33 34 35 36 37 38 39')) >>> 0).toBe(0xcbf43926);
    expect(crc32(new Uint8Array(0)) >>> 0).toBe(0);
  });

  it('1×1 红色像素编码为合法 PNG（签名/IHDR/IDAT 可解压回带 filter 的原始扫描线/IEND）', async () => {
    const png = await encodeRgbaToPng(u8('ff 00 00 ff'), 1, 1);
    expect(Array.from(png.subarray(0, 8))).toEqual([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    const chunks = parsePng(png);
    expect(chunks.map((c) => c.type)).toEqual(['IHDR', 'IDAT', 'IEND']);
    const ihdr = new DataView(chunks[0].data.buffer, chunks[0].data.byteOffset, chunks[0].data.byteLength);
    expect(ihdr.getUint32(0, false)).toBe(1);
    expect(ihdr.getUint32(4, false)).toBe(1);
    expect(chunks[0].data[8]).toBe(8); // bit depth
    expect(chunks[0].data[9]).toBe(6); // color type RGBA
    expect(chunks[0].data[10]).toBe(0); // compression
    expect(chunks[0].data[11]).toBe(0); // filter
    expect(chunks[0].data[12]).toBe(0); // interlace
    const raw = inflateSync(Buffer.from(chunks[1].data));
    expect(Array.from(raw)).toEqual([0, 0xff, 0x00, 0x00, 0xff]);
    expect(chunks[2].data.length).toBe(0);
  });

  it('多行多列：每行独立 filter=0，行内 RGBA 顺序保持', async () => {
    const rgba = new Uint8Array([
      1, 2, 3, 4, 5, 6, 7, 8,
      9, 10, 11, 12, 13, 14, 15, 16,
      17, 18, 19, 20, 250, 251, 252, 253,
    ]);
    const png = await encodeRgbaToPng(rgba, 2, 3);
    const chunks = parsePng(png);
    const raw = Array.from(inflateSync(Buffer.from(chunks[1].data)));
    expect(raw).toEqual([
      0, 1, 2, 3, 4, 5, 6, 7, 8,
      0, 9, 10, 11, 12, 13, 14, 15, 16,
      0, 17, 18, 19, 20, 250, 251, 252, 253,
    ]);
  });

  it('非法尺寸/超限尺寸抛 TOO_LARGE；像素长度不匹配抛 INVALID_IMAGE', async () => {
    const one = u8('ff 00 00 ff');
    for (const [w, h] of [
      [0, 1],
      [1, 0],
      [-1, 2],
      [1.5, 2],
      [MAX_SCREENSHOT_DIMENSION + 1, 1],
      [1, MAX_SCREENSHOT_DIMENSION + 1],
      [MAX_SCREENSHOT_DIMENSION, MAX_SCREENSHOT_DIMENSION],
    ]) {
      await expect(encodeRgbaToPng(one, w, h), `${w}x${h}`).rejects.toMatchObject({ code: 'TOO_LARGE' });
    }
    // 恰好在上限内的极限像素数（4000 万）不会因尺寸被拒，只检查数据长度
    expect(MAX_SCREENSHOT_PIXELS).toBe(40_000_000);
    await expect(encodeRgbaToPng(new Uint8Array(8), 2, 2)).rejects.toMatchObject({ code: 'INVALID_IMAGE' });
  });

  it('运行环境缺少 CompressionStream 时安全失败为 ENCODE_FAILED（不崩溃、不上传半成品）', async () => {
    const g = globalThis as unknown as { CompressionStream?: unknown };
    const original = g.CompressionStream;
    g.CompressionStream = undefined;
    try {
      await expect(encodeRgbaToPng(u8('ff 00 00 ff'), 1, 1)).rejects.toMatchObject({ code: 'ENCODE_FAILED' });
    } finally {
      g.CompressionStream = original;
    }
    // 恢复后正常编码
    await expect(encodeRgbaToPng(u8('ff 00 00 ff'), 1, 1)).resolves.toBeInstanceOf(Uint8Array);
  });
});

describe('F22 uploadClipboardScreenshot 流程', () => {
  const pixel = u8('0a 0b 0c ff');

  function deps(image: ClipboardImageLike | null = makeImage(1, 1, pixel)) {
    const invokeUpload = vi.fn(async () => successResult);
    const readImage = vi.fn<() => Promise<ClipboardImageLike | null>>(async () => image);
    return { invokeUpload, readImage, image };
  }

  it('读取剪贴板图片 → 编码 PNG → 把字节数组/目标目录交给 Rust 命令 → 返回任务信息并 close 原生图片', async () => {
    const d = deps();
    const res = await uploadClipboardScreenshot({ targetRemotePath: '/相册/截图' }, d as ClipboardUploadDeps);
    expect(res).toEqual(successResult);
    expect(d.readImage).toHaveBeenCalledTimes(1);
    expect(d.invokeUpload).toHaveBeenCalledTimes(1);
    const arg = (d.invokeUpload.mock.calls[0] as unknown as [{ imageBytes: number[]; name: string | null; targetRemotePath: string | null }])[0];
    expect(arg.targetRemotePath).toBe('/相册/截图');
    expect(arg.name).toBeNull();
    expect(arg.imageBytes.slice(0, 8)).toEqual([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    expect(Array.isArray(arg.imageBytes)).toBe(true);
    expect(arg.imageBytes.length).toBeGreaterThan(8);
    expect((d.image as ReturnType<typeof makeImage>).closed).toBe(true);
  });

  it('缺省目标目录与文件名传 null，由 Rust 决定（默认 / 与安全文件名）', async () => {
    const d = deps();
    await uploadClipboardScreenshot({}, d);
    const arg = (d.invokeUpload.mock.calls[0] as unknown as [{ imageBytes: number[]; name: string | null; targetRemotePath: string | null }])[0];
    expect(arg.name).toBeNull();
    expect(arg.targetRemotePath).toBeNull();
  });

  it('剪贴板无图片：明确提示 NO_IMAGE，不 invoke 上传，不崩溃', async () => {
    const d = deps(null);
    await expect(uploadClipboardScreenshot({}, d as ClipboardUploadDeps)).rejects.toMatchObject({
      code: 'NO_IMAGE',
      message: '剪贴板中没有图片，请先截图或复制一张图片',
    });
    expect(d.invokeUpload).not.toHaveBeenCalled();
  });

  it('剪贴板为空错误（ERR_CLIPBOARD_EMPTY）映射为 NO_IMAGE', async () => {
    const d = deps();
    d.readImage.mockRejectedValueOnce(new Error('ERR_CLIPBOARD_EMPTY'));
    await expect(uploadClipboardScreenshot({}, d)).rejects.toMatchObject({ code: 'NO_IMAGE' });
  });

  it('权限被拒绝：映射 PERMISSION_DENIED 并给出可操作提示', async () => {
    for (const raw of [
      'clipboard read not allowed',
      'Permission denied (os error 5)',
      'forbidden',
      'HTTP 403',
    ]) {
      const d = deps();
      d.readImage.mockRejectedValueOnce(new Error(raw));
      await expect(uploadClipboardScreenshot({}, d), raw).rejects.toMatchObject({
        code: 'PERMISSION_DENIED',
        message: '无法读取系统剪贴板（权限被拒绝），请允许剪贴板读取权限后重试',
      });
      expect(d.invokeUpload).not.toHaveBeenCalled();
    }
  });

  it('超大图片（尺寸超限）：TOO_LARGE，不读取像素、不 invoke，且释放原生图片', async () => {
    const rgba = vi.fn(async () => new Uint8Array(4));
    const img = makeImage(MAX_SCREENSHOT_DIMENSION + 1, 10, new Uint8Array(0));
    img.rgba = rgba;
    const d = deps(img);
    await expect(uploadClipboardScreenshot({}, d)).rejects.toMatchObject({ code: 'TOO_LARGE' });
    expect(rgba).not.toHaveBeenCalled();
    expect(d.invokeUpload).not.toHaveBeenCalled();
    expect(img.closed).toBe(true);
  });

  it('像素超过 4000 万（即便单边未超 16384）拒绝', async () => {
    const img = makeImage(10000, 5000, new Uint8Array(0));
    const d = deps(img);
    const err = await uploadClipboardScreenshot({}, d).catch((e) => e as ClipboardUploadError);
    expect(err).toBeInstanceOf(ClipboardUploadError);
    expect((err as ClipboardUploadError).code).toBe('TOO_LARGE');
    expect((err as ClipboardUploadError).message).toContain('10000×5000');
    expect(d.invokeUpload).not.toHaveBeenCalled();
  });

  it('RGBA 数据长度不匹配/尺寸非法：INVALID_IMAGE', async () => {
    const imgShort = makeImage(2, 2, new Uint8Array(4));
    const short = deps(imgShort);
    await expect(uploadClipboardScreenshot({}, short)).rejects.toMatchObject({ code: 'INVALID_IMAGE' });
    expect(short.invokeUpload).not.toHaveBeenCalled();
    const imgZero = makeImage(0, 5, new Uint8Array(0));
    const zero = deps(imgZero);
    await expect(uploadClipboardScreenshot({}, zero)).rejects.toMatchObject({ code: 'INVALID_IMAGE' });
    expect(imgShort.closed).toBe(true);
    expect(imgZero.closed).toBe(true);
  });

  it('Rust 入队失败/临时目录失败：UPLOAD_FAILED 携带原因；PNG 16MB 级别仍在上限内', async () => {
    expect(MAX_SCREENSHOT_PNG_BYTES).toBe(32 * 1024 * 1024);
    const enqueueFail = deps();
    enqueueFail.invokeUpload.mockRejectedValueOnce(new Error('ERR_CLIPBOARD_ENQUEUE: 磁盘空间不足'));
    const err1 = await uploadClipboardScreenshot({}, enqueueFail).then(
      () => null,
      (e: unknown) => e as ClipboardUploadError,
    );
    expect(err1).toBeInstanceOf(ClipboardUploadError);
    {
      const e1 = err1 as ClipboardUploadError;
      expect(e1.code).toBe('UPLOAD_FAILED');
      expect(e1.message).toContain('无法加入上传队列');
      expect(e1.message).toContain('磁盘空间不足');
    }

    const tempFail = deps();
    tempFail.invokeUpload.mockRejectedValueOnce('ERR_CLIPBOARD_TEMP');
    const err2 = await uploadClipboardScreenshot({}, tempFail).then(
      () => null,
      (e: unknown) => e as ClipboardUploadError,
    );
    {
      const e2 = err2 as ClipboardUploadError;
      expect(e2.code).toBe('UPLOAD_FAILED');
      expect(e2.message).toContain('无法写入截图临时文件');
    }

    const badPng = deps();
    badPng.invokeUpload.mockRejectedValueOnce('ERR_CLIPBOARD_NOT_PNG');
    await expect(uploadClipboardScreenshot({}, badPng)).rejects.toMatchObject({ code: 'INVALID_IMAGE' });
  });

  it('toClipboardUploadError：已有错误原样返回，未知错误包装为 UPLOAD_FAILED', () => {
    const known = new ClipboardUploadError('NO_IMAGE', 'x');
    expect(toClipboardUploadError(known)).toBe(known);
    expect(toClipboardUploadError(undefined)).toMatchObject({ code: 'UPLOAD_FAILED' });
    expect(toClipboardUploadError(new Error('ERR_CLIPBOARD_TOO_LARGE')).code).toBe('TOO_LARGE');
    expect(toClipboardUploadError(new Error('ERR_CLIPBOARD_PATH_INVALID')).code).toBe('UPLOAD_FAILED');
    expect(toClipboardUploadError(new Error('ERR_CLIPBOARD_PATH_INVALID')).message).toContain('上传目标目录无效');
    expect(toClipboardUploadError(new Error('ERR_CLIPBOARD_NOT_PNG')).code).toBe('INVALID_IMAGE');
    expect(toClipboardUploadError(new Error('ERR_CLIPBOARD_ENCODE')).code).toBe('UPLOAD_FAILED');
    expect(toClipboardUploadError(new ClipboardUploadError('ENCODE_FAILED', '无法编码')).code).toBe('ENCODE_FAILED');
    expect(toClipboardUploadError(new Error('ERR_CLIPBOARD_FAILED')).code).toBe('UPLOAD_FAILED');
    expect(toClipboardUploadError(new Error('未知异常')).message).toContain('未知异常');
  });
});

describe('F22 createClipboardScreenshotUploader 状态控制', () => {
  it('成功：busy 期间为 true，完成后复位并向 onSuccess 返回结果；缺省目标目录为 "/"', async () => {
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    const invokeUpload = vi.fn(async () => {
      await gate;
      return successResult;
    });
    const onSuccess = vi.fn();
    const onError = vi.fn();
    const img = makeImage(1, 1, u8('01 02 03 04'));
    const uploader = createClipboardScreenshotUploader({
      onSuccess,
      onError,
      deps: { readImage: vi.fn(async () => img), invokeUpload },
    });
    expect(uploader.busy.value).toBe(false);
    const p = uploader.run();
    expect(uploader.busy.value).toBe(true);
    // busy 期间重复点击被忽略：不读剪贴板、不重复入队
    await expect(uploader.run('/other')).resolves.toBeNull();
    expect(invokeUpload).toHaveBeenCalledTimes(0);
    release();
    await expect(p).resolves.toEqual(successResult);
    expect(uploader.busy.value).toBe(false);
    expect(onSuccess).toHaveBeenCalledWith(successResult);
    expect(onError).not.toHaveBeenCalled();
    const arg = (invokeUpload.mock.calls[0] as unknown as [{ targetRemotePath: string | null }])[0];
    expect(arg.targetRemotePath).toBe('/');
  });

  it('传入当前目录：targetRemotePath 原样交给 Rust 校验，不由前端拼接文件名', async () => {
    const invokeUpload = vi.fn(async () => successResult);
    const uploader = createClipboardScreenshotUploader({
      onSuccess: vi.fn(),
      onError: vi.fn(),
      deps: { readImage: vi.fn(async () => makeImage(1, 1, u8('01 02 03 04'))), invokeUpload },
    });
    const res = await uploader.run('/我的图片/2026');
    expect(res).toEqual(successResult);
    const arg = (invokeUpload.mock.calls[0] as unknown as [{ targetRemotePath: string | null; name: string | null }])[0];
    expect(arg.targetRemotePath).toBe('/我的图片/2026');
    expect(arg.name).toBeNull();
    expect(uploader.busy.value).toBe(false);
  });

  it('失败：onError 收到结构化 ClipboardUploadError，busy 复位后可以重试成功', async () => {
    const readImage = vi
      .fn<() => Promise<ClipboardImageLike | null>>()
      .mockRejectedValueOnce(new Error('ERR_CLIPBOARD_EMPTY'))
      .mockResolvedValueOnce(makeImage(1, 1, u8('01 02 03 04')));
    const onSuccess = vi.fn();
    const onError = vi.fn();
    const uploader = createClipboardScreenshotUploader({
      onSuccess,
      onError,
      deps: { readImage, invokeUpload: vi.fn(async () => successResult) },
    });
    await expect(uploader.run('/')).resolves.toBeNull();
    expect(uploader.busy.value).toBe(false);
    expect(onError).toHaveBeenCalledTimes(1);
    const err = onError.mock.calls[0][0] as ClipboardUploadError;
    expect(err).toBeInstanceOf(ClipboardUploadError);
    expect(err.code).toBe('NO_IMAGE');
    expect(err.message).toContain('剪贴板中没有图片');
    expect(onSuccess).not.toHaveBeenCalled();
    await expect(uploader.run('/')).resolves.toEqual(successResult);
    expect(onSuccess).toHaveBeenCalledWith(successResult);
    expect(readImage).toHaveBeenCalledTimes(2);
  });

  it('权限拒绝：onError 得到 PERMISSION_DENIED，busy 复位', async () => {
    const onError = vi.fn();
    const uploader = createClipboardScreenshotUploader({
      onSuccess: vi.fn(),
      onError,
      deps: {
        readImage: vi.fn(async () => {
          throw new Error('not allowed to read clipboard');
        }),
      },
    });
    await expect(uploader.run('/')).resolves.toBeNull();
    expect((onError.mock.calls[0][0] as ClipboardUploadError).code).toBe('PERMISSION_DENIED');
    expect(uploader.busy.value).toBe(false);
    // 确认测试用 ASCII 字符串常量等价（避免误改大小写/描述）
    expect(ascii('PNG')).toEqual([80, 78, 71]);
  });
});
