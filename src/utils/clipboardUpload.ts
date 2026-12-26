/**
 * F22-B 剪贴板截图上传（前端）：
 * 1. 通过 Tauri clipboard-manager 插件 `readImage()` 读取系统剪贴板图片（RGBA 像素）；
 * 2. 在本地把 RGBA 编码为标准 PNG（filter 0 + zlib deflate + CRC32 分块），前端先做尺寸/大小校验；
 * 3. 把 PNG 字节交给 Rust 命令 `f22_upload_clipboard_screenshot`：Rust 校验 PNG、生成安全唯一文件名、
 *    写入应用专属临时目录并加入现有上传队列（排队/进度/暂停/重试沿用现有传输体系）；
 * 4. 各阶段错误统一成 ClipboardUploadError（带 code），由 UI 转成明确提示。
 */
import { ref, type Ref } from 'vue';
import { readImage } from '@tauri-apps/plugin-clipboard-manager';
import { invokeCmd } from '../api/client';

export const MAX_SCREENSHOT_PNG_BYTES = 32 * 1024 * 1024;
export const MAX_SCREENSHOT_DIMENSION = 16_384;
/** 40MP 像素上限：在读取/编码前拦截异常大图，避免内存峰值过高（4K 截图约 8MP） */
export const MAX_SCREENSHOT_PIXELS = 40_000_000;

export interface ClipboardUploadResult {
  taskId: string;
  taskIds: string[];
  name: string;
  remotePath: string;
  sizeBytes: number;
}

export type ClipboardUploadErrorCode =
  | 'NO_IMAGE'
  | 'PERMISSION_DENIED'
  | 'READ_FAILED'
  | 'TOO_LARGE'
  | 'INVALID_IMAGE'
  | 'ENCODE_FAILED'
  | 'UPLOAD_FAILED';

export class ClipboardUploadError extends Error {
  constructor(
    public readonly code: ClipboardUploadErrorCode,
    message: string,
    public readonly detail?: string,
  ) {
    super(message);
    this.name = 'ClipboardUploadError';
  }
}

/** 把 RGBA 像素编码为标准 8-bit RGBA PNG（color type 6）。 */
export async function encodeRgbaToPng(rgba: Uint8Array, width: number, height: number): Promise<Uint8Array> {
  if (
    !Number.isInteger(width) ||
    !Number.isInteger(height) ||
    width <= 0 ||
    height <= 0 ||
    width > MAX_SCREENSHOT_DIMENSION ||
    height > MAX_SCREENSHOT_DIMENSION ||
    width * height > MAX_SCREENSHOT_PIXELS
  ) {
    throw new ClipboardUploadError('TOO_LARGE', '剪贴板图片尺寸无效或过大，无法上传');
  }
  const stride = width * 4;
  if (rgba.length !== stride * height) {
    throw new ClipboardUploadError('INVALID_IMAGE', '剪贴板中的图片数据不完整，无法上传');
  }

  // 1) 原始扫描线：每行 1 字节 filter(0) + RGBA 行数据
  const raw = new Uint8Array((stride + 1) * height);
  for (let y = 0; y < height; y += 1) {
    const dst = y * (stride + 1);
    raw[dst] = 0;
    raw.set(rgba.subarray(y * stride, y * stride + stride), dst + 1);
  }

  // 2) zlib 压缩（PNG IDAT 要求 zlib 包装的 deflate 流）
  if (typeof CompressionStream !== 'function') {
    throw new ClipboardUploadError('ENCODE_FAILED', '当前环境不支持图片压缩编码，无法上传剪贴板截图');
  }
  const cs = new CompressionStream('deflate');
  const writer = cs.writable.getWriter();
  const writeDone = writer.write(raw).then(() => writer.close());
  const reader = cs.readable.getReader();
  const parts: Uint8Array[] = [];
  let idatLen = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    if (value) {
      parts.push(value);
      idatLen += value.length;
    }
  }
  await writeDone;
  const idat = new Uint8Array(idatLen);
  let off = 0;
  for (const part of parts) {
    idat.set(part, off);
    off += part.length;
  }

  // 3) 组装 PNG：签名 + IHDR + IDAT + IEND
  const ihdr = new Uint8Array(13);
  const view = new DataView(ihdr.buffer);
  view.setUint32(0, width, false);
  view.setUint32(4, height, false);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // color type: RGBA
  ihdr[10] = 0; // compression
  ihdr[11] = 0; // filter
  ihdr[12] = 0; // interlace

  const chunk = (type: string, data: Uint8Array): Uint8Array => {
    const out = new Uint8Array(12 + data.length);
    const dv = new DataView(out.buffer);
    dv.setUint32(0, data.length, false);
    out[4] = type.charCodeAt(0);
    out[5] = type.charCodeAt(1);
    out[6] = type.charCodeAt(2);
    out[7] = type.charCodeAt(3);
    out.set(data, 8);
    dv.setUint32(8 + data.length, crc32(out.subarray(4, 8 + data.length)), false);
    return out;
  };

  const sig = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  const ihdrChunk = chunk('IHDR', ihdr);
  const idatChunk = chunk('IDAT', idat);
  const iendChunk = chunk('IEND', new Uint8Array(0));
  const png = new Uint8Array(sig.length + ihdrChunk.length + idatChunk.length + iendChunk.length);
  png.set(sig, 0);
  png.set(ihdrChunk, sig.length);
  png.set(idatChunk, sig.length + ihdrChunk.length);
  png.set(iendChunk, sig.length + ihdrChunk.length + idatChunk.length);
  return png;
}

let crcTable: Uint32Array | null = null;
function getCrcTable(): Uint32Array {
  if (crcTable) return crcTable;
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) {
      c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[n] = c >>> 0;
  }
  crcTable = table;
  return table;
}

/** PNG 分块 CRC32（覆盖 4 字节 type + data）。 */
export function crc32(bytes: Uint8Array): number {
  const table = getCrcTable();
  let c = 0xffffffff;
  for (let i = 0; i < bytes.length; i += 1) {
    c = table[(c ^ bytes[i]) & 0xff] ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

/** 插件 readImage() 返回的 Image（只取本流程用到的成员，便于测试替身）。 */
export interface ClipboardImageLike {
  size(): Promise<{ width: number; height: number }>;
  rgba(): Promise<Uint8Array>;
  close?(): Promise<void>;
}

export interface ClipboardUploadDeps {
  readImage?: () => Promise<ClipboardImageLike | null | undefined>;
  invokeUpload?: (args: {
    imageBytes: number[];
    name: string | null;
    targetRemotePath: string | null;
  }) => Promise<ClipboardUploadResult>;
}

export interface ClipboardUploadOptions {
  /** 远端目标目录：调用方传当前目录；缺省为 "/"（后端校验绝对路径，不允许注入） */
  targetRemotePath?: string;
  /** 可选文件名提示（缺省由 Rust 生成 139PanNext_截图_时间.png） */
  name?: string;
}

function defaultDeps(): Required<ClipboardUploadDeps> {
  return {
    readImage: () => readImage() as unknown as Promise<ClipboardImageLike>,
    invokeUpload: (args) => invokeCmd<ClipboardUploadResult>('f22_upload_clipboard_screenshot', args),
  };
}

function messageOf(e: unknown): string {
  if (typeof e === 'string') return e;
  if (e instanceof Error) return e.message;
  return String(e ?? '');
}

/** 把插件/后端/编码错误归类为对用户有意义的提示。 */
export function toClipboardUploadError(e: unknown): ClipboardUploadError {
  if (e instanceof ClipboardUploadError) return e;
  const raw = messageOf(e);
  if (/not\s*allowed|denied|permission|forbidden|403/i.test(raw)) {
    return new ClipboardUploadError('PERMISSION_DENIED', '无法读取系统剪贴板（权限被拒绝），请允许剪贴板读取权限后重试', raw);
  }
  if (/ERR_CLIPBOARD_EMPTY/.test(raw)) return new ClipboardUploadError('NO_IMAGE', '剪贴板中没有图片，请先截图或复制一张图片', raw);
  if (/ERR_CLIPBOARD_TOO_LARGE/.test(raw)) return new ClipboardUploadError('TOO_LARGE', '剪贴板图片过大，超过 32 MB 上限，无法上传', raw);
  if (/ERR_CLIPBOARD_NOT_PNG/.test(raw)) {
    return new ClipboardUploadError('INVALID_IMAGE', '剪贴板中的图片不是有效的 PNG 数据，无法上传', raw);
  }
  if (/ERR_CLIPBOARD_PATH_INVALID/.test(raw)) return new ClipboardUploadError('UPLOAD_FAILED', '上传目标目录无效，无法上传剪贴板截图', raw);
  if (/ERR_CLIPBOARD_TEMP/.test(raw)) return new ClipboardUploadError('UPLOAD_FAILED', '无法写入截图临时文件，请检查磁盘空间或应用数据目录权限后重试', raw);
  if (/ERR_CLIPBOARD_ENQUEUE|ERR_UPLOAD/.test(raw)) {
    const detailText = raw.replace(/^ERR_[A-Z_]+:/, '');
    return new ClipboardUploadError('UPLOAD_FAILED', `无法加入上传队列：${detailText || '请稍后重试'}`, raw);
  }
  if (/ERR_CLIPBOARD_FAILED/.test(raw)) return new ClipboardUploadError('UPLOAD_FAILED', '处理剪贴板截图失败，请稍后重试', raw);
  return new ClipboardUploadError('UPLOAD_FAILED', `上传剪贴板截图失败：${raw || '未知错误'}`, raw);
}

/**
 * 读取系统剪贴板图片 → 校验 → 编码 PNG → 交给 Rust 入队。
 * 成功返回任务信息；失败抛出 ClipboardUploadError（由调用方转成提示）。
 */
export async function uploadClipboardScreenshot(
  opts: ClipboardUploadOptions = {},
  deps?: ClipboardUploadDeps,
): Promise<ClipboardUploadResult> {
  const d = { ...defaultDeps(), ...(deps || {}) };

  // 1) 读取系统剪贴板
  let image: ClipboardImageLike | null | undefined;
  try {
    image = await d.readImage();
  } catch (e) {
    throw toClipboardUploadError(e);
  }
  if (!image) {
    throw new ClipboardUploadError('NO_IMAGE', '剪贴板中没有图片，请先截图或复制一张图片');
  }

  // 2) 取尺寸与 RGBA 像素（用完关闭原生资源）
  let width = 0;
  let height = 0;
  let rgba: Uint8Array;
  try {
    const size = await image.size();
    width = Math.trunc(Number(size?.width));
    height = Math.trunc(Number(size?.height));
    if (!Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0) {
      throw new ClipboardUploadError('INVALID_IMAGE', '剪贴板中的图片尺寸无效，无法上传');
    }
    if (width > MAX_SCREENSHOT_DIMENSION || height > MAX_SCREENSHOT_DIMENSION || width * height > MAX_SCREENSHOT_PIXELS) {
      throw new ClipboardUploadError(
        'TOO_LARGE',
        `剪贴板图片过大（${width}×${height}），超过可上传的尺寸上限，无法上传`,
      );
    }
    const buf = await image.rgba();
    rgba = buf instanceof Uint8Array ? buf : new Uint8Array(buf as ArrayBufferLike);
  } catch (e) {
    throw toClipboardUploadError(e);
  } finally {
    try {
      await image.close?.();
    } catch {
      // 忽略关闭失败：不影响已读取的数据与上传流程
    }
  }
  if (rgba.length !== width * height * 4) {
    throw new ClipboardUploadError('INVALID_IMAGE', '剪贴板中的图片数据不完整，无法上传');
  }

  // 3) 编码 PNG 并做大小上限校验（与 Rust MAX_CLIPBOARD_PNG_BYTES 一致）
  let png: Uint8Array;
  try {
    png = await encodeRgbaToPng(rgba, width, height);
  } catch (e) {
    throw toClipboardUploadError(e);
  }
  if (png.length === 0) {
    throw new ClipboardUploadError('INVALID_IMAGE', '剪贴板中的图片数据为空，无法上传');
  }
  if (png.length > MAX_SCREENSHOT_PNG_BYTES) {
    const mb = (png.length / (1024 * 1024)).toFixed(1);
    throw new ClipboardUploadError('TOO_LARGE', `剪贴板图片过大（${mb} MB），超过 32 MB 上限，无法上传`);
  }

  // 4) 交给 Rust：校验 PNG 魔数/结构、安全文件名、写应用专属临时目录、加入现有上传队列
  try {
    return await d.invokeUpload({
      imageBytes: Array.from(png),
      name: opts.name ?? null,
      targetRemotePath: opts.targetRemotePath ?? null,
    });
  } catch (e) {
    throw toClipboardUploadError(e);
  }
}

export interface ClipboardScreenshotUploader {
  /** 操作进行中（读取剪贴板/编码/入队），用于禁用按钮与显示 loading */
  busy: Ref<boolean>;
  /** 执行一次上传；成功/失败都通过回调反馈（返回结果或 null） */
  run(targetRemotePath?: string): Promise<ClipboardUploadResult | null>;
}

/** 给 UI 用的小控制器：负责 busy 状态与成功/失败提示分发。 */
export function createClipboardScreenshotUploader(hooks: {
  onSuccess: (result: ClipboardUploadResult) => void;
  onError: (error: ClipboardUploadError) => void;
  deps?: ClipboardUploadDeps;
}): ClipboardScreenshotUploader {
  const busy = ref(false);
  async function run(targetRemotePath?: string): Promise<ClipboardUploadResult | null> {
    if (busy.value) return null;
    busy.value = true;
    try {
      const result = await uploadClipboardScreenshot({ targetRemotePath: targetRemotePath || '/' }, hooks.deps);
      hooks.onSuccess(result);
      return result;
    } catch (e) {
      hooks.onError(toClipboardUploadError(e));
      return null;
    } finally {
      busy.value = false;
    }
  }
  return { busy, run };
}
