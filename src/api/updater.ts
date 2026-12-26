import type { UpdateActivity, UpdateSnapshot } from '../types/api';
import { invokeCmd } from './client';

/** Desktop-only commands. No updater plugin JS API is used or permitted. */
export const updaterApi = {
  getStatus: () => invokeCmd<UpdateSnapshot>('get_update_status'),
  getActivity: () => invokeCmd<UpdateActivity>('get_update_activity'),
  check: () => invokeCmd<UpdateSnapshot>('check_for_update'),
  download: () => invokeCmd<UpdateSnapshot>('download_update'),
  install: (confirmActiveTasks: boolean) =>
    invokeCmd<UpdateSnapshot>('install_update', { confirmActiveTasks }),
  restart: (confirmActiveTasks: boolean) =>
    invokeCmd<void>('restart_for_update', { confirmActiveTasks }),
};
