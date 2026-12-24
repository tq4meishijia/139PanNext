import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open } from '@tauri-apps/plugin-dialog';
import { writeText } from '@tauri-apps/plugin-clipboard-manager';
import { openUrl } from '@tauri-apps/plugin-opener';
import { isTauriRuntime } from '../utils/error';

export async function invokeCmd<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    const msg = typeof e === 'string' ? e : e instanceof Error ? e.message : String(e);
    if (/transformCallback|__TAURI_INTERNALS__|Cannot read properties of undefined/i.test(msg) && !isTauriRuntime()) {
      throw 'ERR_NETWORK:后端未连接（当前未运行在 Tauri 桌面环境中）';
    }
    throw e;
  }
}

export async function listenSafe<T>(event: string, handler: (payload: T) => void): Promise<UnlistenFn> {
  try {
    return await listen<T>(event, (e) => handler(e.payload));
  } catch {
    return () => {};
  }
}

export async function pickDirectory(defaultPath?: string): Promise<string | null> {
  const res = await open({ directory: true, multiple: false, defaultPath: defaultPath || undefined });
  return typeof res === 'string' ? res : null;
}

export async function pickUploadFiles(): Promise<string[]> {
  const res = await open({ directory: false, multiple: true });
  if (!res) return [];
  return Array.isArray(res) ? res : [res];
}

export async function pickUploadFolders(): Promise<string[]> {
  const res = await open({ directory: true, multiple: true });
  if (!res) return [];
  return Array.isArray(res) ? res : [res];
}

export async function copyText(text: string): Promise<void> {
  try {
    await writeText(text);
  } catch (e) {
    if (!isTauriRuntime() && typeof navigator !== 'undefined' && navigator.clipboard) {
      await navigator.clipboard.writeText(text);
      return;
    }
    throw e;
  }
}

export async function openExternal(url: string): Promise<void> {
  await openUrl(url);
}
