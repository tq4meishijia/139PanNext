import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createSSRApp, h } from 'vue';
import { renderToString } from 'vue/server-renderer';
import type { PreventSleepStatus } from './types';

const invokeMock = vi.fn();
const listenMock = vi.fn();

vi.mock('../../api/client', () => ({
  invokeCmd: (...args: unknown[]) => invokeMock(...args),
  listenSafe: (...args: unknown[]) => listenMock(...args),
}));

import { PREVENT_SLEEP_UPDATED_EVENT, preventSleepApi } from './api';
import { indicatorLabel, indicatorTitle, indicatorTone, shouldShowIndicator } from './logic';
import { resetPreventSleepStoreForTests, usePreventSleepStore } from './store';
import PreventSleepIndicator from './PreventSleepIndicator.vue';
import PreventSleepSetting from './PreventSleepSetting.vue';

function makeStatus(over: Partial<PreventSleepStatus> = {}): PreventSleepStatus {
  return {
    enabled: true,
    supported: true,
    platform: 'windows',
    desired: true,
    inhibiting: true,
    activeUploads: 2,
    activeDownloads: 1,
    activeTotal: 3,
    reason: '传输中已阻止系统空闲睡眠（上传 2 个、下载 1 个）',
    lastError: null,
    updatedAtMs: 1,
    ...over,
  };
}

async function render(component: unknown): Promise<string> {
  const app = createSSRApp({ render: () => h(component as never) });
  return renderToString(app);
}

beforeEach(() => {
  resetPreventSleepStoreForTests();
  invokeMock.mockReset();
  listenMock.mockReset();
});

afterEach(() => {
  resetPreventSleepStoreForTests();
  vi.restoreAllMocks();
});

describe('F21 状态栏展示规则（纯函数）', () => {
  it('无状态/无活动/仅期望但已关闭时不显示指示器', () => {
    expect(shouldShowIndicator(null)).toBe(false);
    expect(shouldShowIndicator(undefined)).toBe(false);
    expect(
      shouldShowIndicator(makeStatus({ desired: false, inhibiting: false, activeUploads: 0, activeDownloads: 0, activeTotal: 0 })),
    ).toBe(false);
    // 开关关闭 ⇒ desired 必为 false，即便残留 inhibiting=false 也不显示
    expect(shouldShowIndicator(makeStatus({ enabled: false, desired: false, inhibiting: false }))).toBe(false);
  });

  it('确实阻止中、或期望阻止但尚未生效/失败时显示指示器', () => {
    expect(shouldShowIndicator(makeStatus())).toBe(true);
    expect(shouldShowIndicator(makeStatus({ inhibiting: false }))).toBe(true);
    expect(shouldShowIndicator(makeStatus({ inhibiting: false, lastError: 'SetThreadExecutionState 调用失败' }))).toBe(true);
  });

  it('仅在切实生效时宣称“传输中已阻止系统睡眠”，并按上传/下载数量生成文案', () => {
    expect(indicatorLabel(makeStatus())).toBe('传输中已阻止系统睡眠（上传 2 · 下载 1）');
    expect(indicatorLabel(makeStatus({ activeUploads: 3, activeDownloads: 0 }))).toBe('传输中已阻止系统睡眠（上传 3）');
    expect(indicatorLabel(makeStatus({ activeUploads: 0, activeDownloads: 4 }))).toBe('传输中已阻止系统睡眠（下载 4）');
    expect(indicatorLabel(makeStatus({ activeUploads: 0, activeDownloads: 0 }))).toBe('传输中已阻止系统睡眠');
  });

  it('未生效时区分“请求中 / 不支持 / 失败”，绝不误报已阻止', () => {
    const pending = makeStatus({ inhibiting: false });
    expect(indicatorLabel(pending)).toBe('正在阻止系统睡眠…');
    expect(indicatorTone(pending)).toBe('pending');
    const unsupported = makeStatus({ platform: 'noop', supported: false, inhibiting: false });
    expect(indicatorLabel(unsupported)).toBe('当前平台不支持阻止系统睡眠');
    expect(indicatorTone(unsupported)).toBe('error');
    const failed = makeStatus({ inhibiting: false, lastError: 'SetThreadExecutionState 调用失败（GetLastError=5）' });
    expect(indicatorLabel(failed)).toContain('阻止系统睡眠失败');
    expect(indicatorLabel(failed)).toContain('SetThreadExecutionState 调用失败');
    expect(indicatorTone(failed)).toBe('error');
    expect(indicatorTone(makeStatus())).toBe('inhibiting');
  });

  it('悬浮提示包含原因、活动数量、最近错误与关闭后的重新开启路径', () => {
    const s = makeStatus({ lastError: 'boom' });
    const title = indicatorTitle(s);
    expect(title).toContain(s.reason);
    expect(title).toContain('活动传输：上传 2 个 · 下载 1 个');
    expect(title).toContain('最近错误：boom');
    const off = indicatorTitle(makeStatus({ enabled: false, lastError: null }));
    expect(off).toContain('设置 → 传输设置');
    // reason 里已经包含错误文本时不重复追加
    const reasonHasError = indicatorTitle(makeStatus({ lastError: 'boom', reason: '阻止系统睡眠失败：boom' }));
    expect(reasonHasError.match(/boom/g)?.length).toBe(1);
  });
});

describe('F21 前端 API 封装与事件订阅', () => {
  it('命令名与 camelCase 参数和后端 tauri::command 对齐', async () => {
    invokeMock.mockResolvedValueOnce(makeStatus());
    await preventSleepApi.getStatus();
    expect(invokeMock).toHaveBeenLastCalledWith('prevent_sleep_get_status');

    invokeMock.mockResolvedValueOnce(makeStatus({ enabled: false, desired: false, inhibiting: false }));
    await preventSleepApi.setEnabled(false);
    expect(invokeMock).toHaveBeenLastCalledWith('prevent_sleep_set_enabled', { enabled: false });
  });

  it('订阅事件名与 Rust PREVENT_SLEEP_UPDATED_EVENT 一致', async () => {
    expect(PREVENT_SLEEP_UPDATED_EVENT).toBe('prevent-sleep://updated');
    listenMock.mockResolvedValue(() => {});
    const handler = () => {};
    await preventSleepApi.onUpdated(handler);
    expect(listenMock).toHaveBeenCalledWith('prevent-sleep://updated', handler);
  });
});

describe('F21 前端 store（订阅 + 刷新 + 开关）', () => {
  it('start 先订阅事件再拉取状态；重复 start 幂等，不会重复订阅', async () => {
    let listener: ((s: PreventSleepStatus) => void) | null = null;
    const order: string[] = [];
    listenMock.mockImplementation(async (_evt: string, handler: (s: PreventSleepStatus) => void) => {
      order.push('listen');
      listener = handler;
      return () => {};
    });
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'prevent_sleep_get_status') {
        order.push('get');
        return makeStatus({ inhibiting: false, reason: '正在阻止系统睡眠…' });
      }
      return makeStatus();
    });
    const store = usePreventSleepStore();
    expect(store.state.status).toBeNull();
    await store.start();
    expect(order).toEqual(['listen', 'get']);
    expect(store.state.status?.inhibiting).toBe(false);
    expect(store.state.loaded).toBe(true);

    // 后端事件推送更新状态（无需轮询）
    listener!(makeStatus());
    expect(store.state.status?.inhibiting).toBe(true);
    expect(store.state.status?.activeTotal).toBe(3);

    await store.start();
    expect(listenMock).toHaveBeenCalledTimes(1);
    expect(store.state.loaded).toBe(true);
  });

  it('setEnabled 调后端并写回返回状态；保存期间防重入', async () => {
    let resolveSave: ((s: PreventSleepStatus) => void) | null = null;
    invokeMock.mockImplementationOnce(
      (cmd: string) =>
        new Promise<PreventSleepStatus>((resolve) => {
          if (cmd === 'prevent_sleep_set_enabled') resolveSave = resolve;
        }),
    );
    listenMock.mockResolvedValue(() => {});
    const store = usePreventSleepStore();
    store.state.status = makeStatus();
    const pending = store.setEnabled(false);
    expect(store.state.saving).toBe(true);
    // 保存中再次点击不重复调用后端
    await store.setEnabled(true);
    expect(invokeMock).toHaveBeenCalledTimes(1);
    expect(invokeMock).toHaveBeenCalledWith('prevent_sleep_set_enabled', { enabled: false });
    resolveSave!(makeStatus({ enabled: false, desired: false, inhibiting: false, activeTotal: 3 }));
    const res = await pending;
    expect(res?.enabled).toBe(false);
    expect(store.state.saving).toBe(false);
    expect(store.state.status?.inhibiting).toBe(false);
    expect(store.state.status?.enabled).toBe(false);
  });

  it('保存失败时保留旧状态并记录前端错误；刷新失败不会抛给组件', async () => {
    invokeMock.mockRejectedValueOnce('ERR_PREVENT_SLEEP_SAVE:写入设置失败');
    const store = usePreventSleepStore();
    const before = makeStatus();
    store.state.status = before;
    const res = await store.setEnabled(false);
    expect(res).toBeNull();
    expect(store.state.status).toEqual(before);
    expect(store.state.status?.enabled).toBe(true);
    expect(store.state.status?.inhibiting).toBe(true);
    expect(store.state.error).toContain('写入设置失败');
    expect(store.state.saving).toBe(false);

    invokeMock.mockRejectedValueOnce(new Error('IPC down'));
    const refreshed = await store.refresh();
    expect(refreshed).toBeNull();
    expect(store.state.loaded).toBe(true);
    expect(store.state.error).toBe('IPC down');
  });

  it('stop 释放事件监听，reset 后状态归零', async () => {
    const unlisten = vi.fn();
    listenMock.mockResolvedValue(unlisten);
    invokeMock.mockResolvedValue(makeStatus());
    const store = usePreventSleepStore();
    await store.start();
    store.stop();
    expect(unlisten).toHaveBeenCalledTimes(1);
    resetPreventSleepStoreForTests();
    expect(store.state.status).toBeNull();
    expect(store.state.loaded).toBe(false);
  });
});

describe('F21 Vue 组件（SSR 冒烟：模板/无障碍属性/条件渲染）', () => {
  it('StatusBar 指示器：阻止中渲染 role=status、文案与 tooltip', async () => {
    const store = usePreventSleepStore();
    store.state.status = makeStatus();
    const html = await render(PreventSleepIndicator);
    expect(html).toContain('data-testid="prevent-sleep-indicator"');
    expect(html).toContain('role="status"');
    expect(html).toContain('aria-live="polite"');
    expect(html).toContain('tone-inhibiting');
    expect(html).toContain('传输中已阻止系统睡眠（上传 2 · 下载 1）');
    expect(html).toContain('活动传输：上传 2 个 · 下载 1 个');
  });

  it('StatusBar 指示器：空闲或尚未加载时不渲染任何节点', async () => {
    const store = usePreventSleepStore();
    expect(await render(PreventSleepIndicator)).not.toContain('prevent-sleep-indicator');
    store.state.status = makeStatus({ desired: false, inhibiting: false, activeUploads: 0, activeDownloads: 0, activeTotal: 0 });
    expect(await render(PreventSleepIndicator)).not.toContain('prevent-sleep-indicator');
    store.state.status = makeStatus({ inhibiting: false, lastError: 'SetThreadExecutionState 调用失败' });
    const html = await render(PreventSleepIndicator);
    expect(html).toContain('tone-error');
    expect(html).toContain('阻止系统睡眠失败');
  });

  it('设置项开关：role=switch、aria-checked 反映开关、未加载前禁用', async () => {
    const store = usePreventSleepStore();
    const loading = await render(PreventSleepSetting);
    expect(loading).toContain('id="prevent-sleep-title"');
    expect(loading).toContain('传输时阻止休眠');
    expect(loading).toContain('role="switch"');
    expect(loading).toContain('aria-checked="true"');
    expect(loading).toContain(' disabled');
    expect(loading).toContain('正在读取阻止休眠状态…');

    store.state.loaded = true;
    store.state.status = makeStatus({ inhibiting: false, reason: '正在阻止系统睡眠…' });
    const on = await render(PreventSleepSetting);
    expect(on).not.toContain(' disabled');
    expect(on).toContain('aria-checked="true"');
    expect(on).toContain('正在阻止系统睡眠…');

    store.state.status = makeStatus({ enabled: false, desired: false, inhibiting: false, reason: '已关闭「传输时阻止休眠」' });
    const off = await render(PreventSleepSetting);
    expect(off).toContain('aria-checked="false"');
    expect(off).toContain('已关闭：传输期间不会阻止系统空闲睡眠');

    store.state.status = makeStatus({ platform: 'noop', supported: false, inhibiting: false, lastError: null });
    const unsupported = await render(PreventSleepSetting);
    expect(unsupported).toContain('data-testid="prevent-sleep-unsupported"');
    expect(unsupported).toContain('仅 Windows 生效');
  });
});
