import type { FileItem, StorageDomain } from '../types/api';
import { invokeCmd } from './client';

/** 预览类型（后端按文件名扩展名判定，不信任远端 MIME）。 */
export type PreviewKind = 'image' | 'audio' | 'video' | 'pdf' | 'text' | 'office' | 'unsupported';

/**
 * 预览模式：
 * - `url`：后端换取的临时签名直链，交给原生 <img>/<audio>/<video>/<iframe> 加载；
 * - `text`：后端已抓取并安全解码的只读文本（≤ 512 KB，超限截断）；
 * - `none`：不支持应用内预览，`reason` 给出说明。
 */
export type PreviewMode = 'url' | 'text' | 'none';

export interface PreviewInfo {
  kind: PreviewKind;
  mode: PreviewMode;
  name: string;
  size: number;
  url?: string;
  text?: string;
  truncated?: boolean;
  maxBytes?: number;
  encoding?: string;
  lossy?: boolean;
  reason?: string;
}

export const previewApi = {
  /** 获取单个文件的预览描述；不修改云端文件。 */
  get: (item: FileItem, domain?: StorageDomain | null) =>
    invokeCmd<PreviewInfo>('get_preview', { item, domain: domain || null }),
};
