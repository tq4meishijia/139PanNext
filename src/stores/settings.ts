import { reactive } from 'vue';
import type { TransferSettings } from '../types/api';
import { transfersApi } from '../api/transfers';

export const DEFAULT_SETTINGS: TransferSettings = {
  downloadConcurrency: 4,
  uploadConcurrency: 2,
  defaultDownloadDir: '',
  maxUploadBps: 0,
  maxDownloadBps: 0,
  notifyOnComplete: true,
};

/**
 * 归一化传输设置：兼容旧后端/旧快照缺少 `notifyOnComplete` 的载荷（默认开启），
 * 也兼容数值字段缺失的情况。前端保存载荷始终包含该字段，供后端持久化。
 */
export function normalizeTransferSettings(raw: Partial<TransferSettings> | null | undefined): TransferSettings {
  const s = raw ?? {};
  return {
    downloadConcurrency:
      typeof s.downloadConcurrency === 'number' && Number.isFinite(s.downloadConcurrency)
        ? s.downloadConcurrency
        : DEFAULT_SETTINGS.downloadConcurrency,
    uploadConcurrency:
      typeof s.uploadConcurrency === 'number' && Number.isFinite(s.uploadConcurrency)
        ? s.uploadConcurrency
        : DEFAULT_SETTINGS.uploadConcurrency,
    defaultDownloadDir: typeof s.defaultDownloadDir === 'string' ? s.defaultDownloadDir : '',
    maxUploadBps:
      typeof s.maxUploadBps === 'number' && Number.isFinite(s.maxUploadBps) ? s.maxUploadBps : 0,
    maxDownloadBps:
      typeof s.maxDownloadBps === 'number' && Number.isFinite(s.maxDownloadBps) ? s.maxDownloadBps : 0,
    notifyOnComplete: s.notifyOnComplete !== false,
  };
}

const state = reactive({
  settings: { ...DEFAULT_SETTINGS } as TransferSettings,
  dialogOpen: false,
  loaded: false,
});

export function useSettingsStore() {
  const load = async (): Promise<TransferSettings | null> => {
    try {
      const s = normalizeTransferSettings(await transfersApi.getTransferSettings());
      state.settings = { ...s };
      state.loaded = true;
      return s;
    } catch {
      return null;
    }
  };

  const applySaved = (s: TransferSettings) => {
    state.settings = { ...normalizeTransferSettings(s) };
  };

  /**
   * 保存传输设置：仅在 IPC 成功后用后端返回的规范化结果刷新 state；
   * 失败时原样抛出且不改动 state（表单与已生效设置保持回滚语义）。
   */
  const save = async (next: TransferSettings): Promise<TransferSettings> => {
    const saved = normalizeTransferSettings(await transfersApi.setTransferSettings(next));
    state.settings = { ...saved };
    return saved;
  };

  const openDialog = () => {
    state.dialogOpen = true;
    void load();
  };

  const closeDialog = () => {
    state.dialogOpen = false;
  };

  return { state, load, applySaved, save, openDialog, closeDialog };
}
