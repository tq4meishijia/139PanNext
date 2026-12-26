import type { PreventSleepStatus } from './types';

export type IndicatorTone = 'inhibiting' | 'pending' | 'error';

/** 状态栏小组件是否显示：确实在阻止，或本应阻止但尚未生效/失败。 */
export function shouldShowIndicator(status: PreventSleepStatus | null | undefined): boolean {
  if (!status) return false;
  if (status.inhibiting) return true;
  return status.desired && status.enabled;
}

/** 状态栏文案：只在确实生效时宣称“已阻止系统睡眠”。 */
export function indicatorLabel(status: PreventSleepStatus): string {
  if (status.inhibiting) {
    const parts: string[] = [];
    if (status.activeUploads > 0) parts.push(`上传 ${status.activeUploads}`);
    if (status.activeDownloads > 0) parts.push(`下载 ${status.activeDownloads}`);
    return parts.length ? `传输中已阻止系统睡眠（${parts.join(' · ')}）` : '传输中已阻止系统睡眠';
  }
  if (!status.supported) return '当前平台不支持阻止系统睡眠';
  if (status.lastError) return `阻止系统睡眠失败：${status.lastError}`;
  return '正在阻止系统睡眠…';
}

export function indicatorTone(status: PreventSleepStatus): IndicatorTone {
  if (status.inhibiting) return 'inhibiting';
  if (!status.supported || status.lastError) return 'error';
  return 'pending';
}

/** 悬浮提示：后端给出的完整原因 + 活动计数 + 最近的错误（若有）。 */
export function indicatorTitle(status: PreventSleepStatus): string {
  const lines = [status.reason];
  lines.push(`活动传输：上传 ${status.activeUploads} 个 · 下载 ${status.activeDownloads} 个`);
  if (!status.enabled) lines.push('可在「设置 → 传输设置」重新开启「传输时阻止休眠」');
  if (status.lastError && !status.reason.includes(status.lastError)) lines.push(`最近错误：${status.lastError}`);
  return lines.join('\n');
}
