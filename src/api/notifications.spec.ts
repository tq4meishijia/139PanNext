import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('./client', () => ({
  invokeCmd: vi.fn(),
}));

import { invokeCmd } from './client';
import {
  normalizeNotificationState,
  notificationsApi,
  permissionHint,
} from './notifications';

const mockedInvoke = invokeCmd as unknown as ReturnType<typeof vi.fn>;

describe('notifications api — 系统通知命令与权限提示', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it('getState 调用 get_notification_state 并归一化返回值', async () => {
    mockedInvoke.mockResolvedValue({ enabled: true, permission: 'granted', supported: true });
    const s = await notificationsApi.getState();
    expect(mockedInvoke).toHaveBeenCalledWith('get_notification_state');
    expect(s).toEqual({ enabled: true, permission: 'granted', supported: true });
  });

  it('requestPermission 调用 request_notification_permission 并透传 denied', async () => {
    mockedInvoke.mockResolvedValue({ enabled: false, permission: 'denied', supported: true });
    const s = await notificationsApi.requestPermission();
    expect(mockedInvoke).toHaveBeenCalledWith('request_notification_permission');
    expect(s).toEqual({ enabled: false, permission: 'denied', supported: true });
  });

  it('后端异常/旧版本返回非期望结构时降级为 unknown，不抛错', () => {
    expect(normalizeNotificationState(null)).toEqual({
      enabled: false,
      permission: 'unknown',
      supported: true,
    });
    expect(normalizeNotificationState({ permission: 'weird', enabled: 'yes' })).toEqual({
      enabled: false,
      permission: 'unknown',
      supported: true,
    });
    expect(normalizeNotificationState({ enabled: true, permission: 'prompt', supported: false })).toEqual({
      enabled: true,
      permission: 'prompt',
      supported: false,
    });
  });

  it('权限提示：已授权不提示，被拒/待授权/未知均给出诚实文案', () => {
    expect(permissionHint('granted')).toBe('');
    expect(permissionHint('denied')).toContain('已被拒绝');
    expect(permissionHint('denied')).toContain('Windows');
    expect(permissionHint('prompt')).toContain('尚未授权');
    expect(permissionHint('promptWithRationale')).toContain('尚未授权');
    expect(permissionHint('unknown')).toContain('无法确认');
    for (const p of ['denied', 'prompt', 'unknown'] as const) {
      expect(permissionHint(p)).toContain('可能不会');
    }
  });
});
