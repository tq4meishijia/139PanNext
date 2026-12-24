import { reactive } from 'vue';
import type { TransferSettings } from '../types/api';
import { transfersApi } from '../api/transfers';

const DEFAULT_SETTINGS: TransferSettings = {
  downloadConcurrency: 4,
  uploadConcurrency: 2,
  defaultDownloadDir: '',
  maxUploadBps: 0,
  maxDownloadBps: 0,
};

const state = reactive({
  settings: { ...DEFAULT_SETTINGS } as TransferSettings,
  dialogOpen: false,
  loaded: false,
});

export function useSettingsStore() {
  const load = async (): Promise<TransferSettings | null> => {
    try {
      const s = await transfersApi.getTransferSettings();
      state.settings = { ...s };
      state.loaded = true;
      return s;
    } catch {
      return null;
    }
  };

  const applySaved = (s: TransferSettings) => {
    state.settings = { ...s };
  };

  const openDialog = () => {
    state.dialogOpen = true;
    void load();
  };

  const closeDialog = () => {
    state.dialogOpen = false;
  };

  return { state, load, applySaved, openDialog, closeDialog };
}
