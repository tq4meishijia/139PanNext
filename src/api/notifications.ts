import { invokeCmd } from './client';

export type NotificationPermission = 'granted' | 'denied' | 'prompt' | 'promptWithRationale' | 'unknown';

export interface NotificationState {
  enabled: boolean;
  permission: NotificationPermission;
  supported: boolean;
}

const PERMISSIONS: readonly NotificationPermission[] = [
  'granted',
  'denied',
  'prompt',
  'promptWithRationale',
  'unknown',
];

/** 把后端/异常返回值归一化为稳定结构，旧后端缺少字段时保守降级为 unknown。 */
export function normalizeNotificationState(raw: unknown): NotificationState {
  const r = (raw && typeof raw === 'object' ? raw : {}) as Partial<NotificationState>;
  const permission = PERMISSIONS.includes(r.permission as NotificationPermission)
    ? (r.permission as NotificationPermission)
    : 'unknown';
  return {
    enabled: r.enabled === true,
    permission,
    supported: r.supported !== false,
  };
}

/**
 * 根据系统通知权限给出诚实提示；`granted` 无需提示（空字符串）。
 * Windows 桌面端插件仅反映应用层权限，系统「专注助手/通知总开关」关闭时无法探测。
 */
export function permissionHint(permission: NotificationPermission): string {
  switch (permission) {
    case 'granted':
      return '';
    case 'denied':
      return '系统通知权限已被拒绝：请前往 Windows「设置 → 系统 → 通知」开启 139PanNext 的通知权限。任务完成时可能不会弹出系统通知。';
    case 'prompt':
    case 'promptWithRationale':
      return '系统通知权限尚未授权，首次触发通知时可能弹出授权请求；若未允许，任务完成时可能不会显示系统通知。';
    default:
      return '无法确认系统通知权限，任务完成时可能不会弹出系统通知；请检查 Windows「设置 → 系统 → 通知」中 139PanNext 的通知开关。';
  }
}

export const notificationsApi = {
  getState: async (): Promise<NotificationState> =>
    normalizeNotificationState(await invokeCmd<NotificationState>('get_notification_state')),
  requestPermission: async (): Promise<NotificationState> =>
    normalizeNotificationState(
      await invokeCmd<NotificationState>('request_notification_permission'),
    ),
};
