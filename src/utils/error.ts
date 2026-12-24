export interface ParsedIpcError { code: string; message: string; riskCode?: string }
export function parseIpcError(e: unknown): ParsedIpcError {
  const s = typeof e === 'string' ? e : (e instanceof Error ? e.message : String(e));
  if (s.startsWith('SMS_REQUIRED:')) {
    const riskCode = s.slice('SMS_REQUIRED:'.length);
    return { code: 'SMS_REQUIRED', riskCode, message: `已发送短信验证码（风控码 ${riskCode}），请输入收到的 6 位验证码` };
  }
  const idx = s.indexOf(':');
  if (idx > 0 && s.slice(0, idx).startsWith('ERR_')) {
    return { code: s.slice(0, idx), message: s.slice(idx + 1) };
  }
  return { code: 'ERR_UNKNOWN', message: s || '操作失败，请稍后重试' };
}

export function isTauriRuntime(): boolean {
  if (typeof window === 'undefined') return false;
  return Boolean((window as unknown as Record<string, unknown>).__TAURI_INTERNALS__) || location.hostname === 'tauri.localhost';
}
