import { invokeCmd, listenSafe } from '../../api/client';
import { PREVENT_SLEEP_UPDATED_EVENT, type PreventSleepStatus } from './types';

export type Unlisten = () => void;

/** F21 后端命令与事件（只读查询 + 持久化开关）。 */
export const preventSleepApi = {
  getStatus: () => invokeCmd<PreventSleepStatus>('prevent_sleep_get_status'),
  setEnabled: (enabled: boolean) =>
    invokeCmd<PreventSleepStatus>('prevent_sleep_set_enabled', { enabled }),
  onUpdated: (handler: (status: PreventSleepStatus) => void): Promise<Unlisten> =>
    listenSafe<PreventSleepStatus>(PREVENT_SLEEP_UPDATED_EVENT, handler),
};

export { PREVENT_SLEEP_UPDATED_EVENT };
