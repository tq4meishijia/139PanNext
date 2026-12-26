import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { TransferSettings } from '../types/api';

vi.mock('../api/transfers', () => ({
  transfersApi: {
    getTransferSettings: vi.fn(),
    setTransferSettings: vi.fn(),
  },
}));

import { transfersApi } from '../api/transfers';
import {
  DEFAULT_SETTINGS,
  normalizeTransferSettings,
  useSettingsStore,
} from './settings';

const mockedApi = transfersApi as unknown as {
  getTransferSettings: ReturnType<typeof vi.fn>;
  setTransferSettings: ReturnType<typeof vi.fn>;
};

const backendPayload: TransferSettings = {
  downloadConcurrency: 6,
  uploadConcurrency: 3,
  defaultDownloadDir: 'D:/Downloads',
  maxUploadBps: 1024,
  maxDownloadBps: 2048,
  notifyOnComplete: false,
};

describe('settings store — 任务完成通知开关', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    const store = useSettingsStore();
    store.state.settings = { ...DEFAULT_SETTINGS };
    store.state.loaded = false;
  });

  it('默认值：通知开关开启，其余默认设置不变', () => {
    expect(DEFAULT_SETTINGS.notifyOnComplete).toBe(true);
    expect(DEFAULT_SETTINGS.downloadConcurrency).toBe(4);
    expect(DEFAULT_SETTINGS.uploadConcurrency).toBe(2);
    expect(useSettingsStore().state.settings.notifyOnComplete).toBe(true);
  });

  it('旧后端载荷缺少 notifyOnComplete 时，load 后按默认开启兼容', async () => {
    const legacy = {
      downloadConcurrency: 6,
      uploadConcurrency: 3,
      defaultDownloadDir: 'D:/Downloads',
      maxUploadBps: 1024,
      maxDownloadBps: 2048,
    };
    mockedApi.getTransferSettings.mockResolvedValue(legacy);
    const store = useSettingsStore();
    const s = await store.load();
    expect(s?.notifyOnComplete).toBe(true);
    expect(store.state.settings.notifyOnComplete).toBe(true);
    expect(store.state.settings.downloadConcurrency).toBe(6);
    expect(store.state.loaded).toBe(true);
  });

  it('读取后端关闭状态：notifyOnComplete=false 被保留', async () => {
    mockedApi.getTransferSettings.mockResolvedValue({ ...backendPayload, notifyOnComplete: false });
    const store = useSettingsStore();
    await store.load();
    expect(store.state.settings.notifyOnComplete).toBe(false);
    expect(store.state.settings.maxDownloadBps).toBe(2048);
  });

  it('applySaved 兼容缺失字段（旧快照默认开启）并保留显式 false', () => {
    const store = useSettingsStore();
    const legacy = {
      downloadConcurrency: 6,
      uploadConcurrency: 3,
      defaultDownloadDir: 'D:/Downloads',
      maxUploadBps: 1024,
      maxDownloadBps: 2048,
    };
    store.applySaved(legacy as TransferSettings);
    expect(store.state.settings.notifyOnComplete).toBe(true);
    store.applySaved({ ...backendPayload, notifyOnComplete: false });
    expect(store.state.settings.notifyOnComplete).toBe(false);
  });

  it('保存：把含 notifyOnComplete 的完整载荷传给后端并应用返回值', async () => {
    mockedApi.setTransferSettings.mockResolvedValue({ ...backendPayload, notifyOnComplete: true });
    const store = useSettingsStore();
    const next: TransferSettings = { ...backendPayload, notifyOnComplete: true };
    await store.save(next);
    expect(mockedApi.setTransferSettings).toHaveBeenCalledTimes(1);
    expect(mockedApi.setTransferSettings).toHaveBeenCalledWith(next);
    expect(store.state.settings.notifyOnComplete).toBe(true);
    expect(store.state.settings.defaultDownloadDir).toBe('D:/Downloads');
  });

  it('保存后端返回旧结构（缺字段）时按默认 true 应用', async () => {
    mockedApi.setTransferSettings.mockResolvedValue({
      downloadConcurrency: 5,
      uploadConcurrency: 2,
      defaultDownloadDir: 'D:/Downloads',
      maxUploadBps: 0,
      maxDownloadBps: 0,
    });
    const store = useSettingsStore();
    await store.save({ ...backendPayload, notifyOnComplete: true });
    expect(store.state.settings.notifyOnComplete).toBe(true);
    expect(store.state.settings.downloadConcurrency).toBe(5);
  });

  it('保存失败（IPC 拒绝）：错误向上抛出，已生效设置保持不变（回滚语义）', async () => {
    mockedApi.getTransferSettings.mockResolvedValue({ ...backendPayload, notifyOnComplete: false });
    const store = useSettingsStore();
    await store.load();
    const before = { ...store.state.settings };
    mockedApi.setTransferSettings.mockRejectedValue('ERR_STORAGE:磁盘写入失败');
    await expect(store.save({ ...backendPayload, notifyOnComplete: true })).rejects.toBe(
      'ERR_STORAGE:磁盘写入失败',
    );
    expect(store.state.settings).toEqual(before);
    expect(store.state.settings.notifyOnComplete).toBe(false);
  });

  it('load 失败：返回 null 且不清空已生效设置', async () => {
    mockedApi.getTransferSettings.mockResolvedValue({ ...backendPayload, notifyOnComplete: false });
    const store = useSettingsStore();
    await store.load();
    mockedApi.getTransferSettings.mockRejectedValue(new Error('offline'));
    const r = await store.load();
    expect(r).toBeNull();
    expect(store.state.settings.notifyOnComplete).toBe(false);
    expect(store.state.settings.downloadConcurrency).toBe(6);
  });

  it('normalizeTransferSettings：非法字段回退默认值，开关只认显式 false', () => {
    const n = normalizeTransferSettings({
      downloadConcurrency: Number.NaN,
      uploadConcurrency: undefined,
      maxUploadBps: Number.POSITIVE_INFINITY,
      notifyOnComplete: 'false' as unknown as boolean,
    });
    expect(n).toEqual({
      downloadConcurrency: 4,
      uploadConcurrency: 2,
      defaultDownloadDir: '',
      maxUploadBps: 0,
      maxDownloadBps: 0,
      notifyOnComplete: true,
    });
    expect(normalizeTransferSettings(null).notifyOnComplete).toBe(true);
    expect(normalizeTransferSettings({ notifyOnComplete: false }).notifyOnComplete).toBe(false);
  });
});
