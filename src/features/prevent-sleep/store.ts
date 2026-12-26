import { reactive } from 'vue';
import { preventSleepApi } from './api';
import type { PreventSleepStatus } from './types';

interface PreventSleepState {
  status: PreventSleepStatus | null;
  /** 首次查询是否已经完成（成功或失败）。 */
  loaded: boolean;
  /** 正在保存开关。 */
  saving: boolean;
  /** 最近一次前端侧调用错误（后端 lastError 在 status.lastError 中）。 */
  error: string;
}

const state = reactive<PreventSleepState>({
  status: null,
  loaded: false,
  saving: false,
  error: '',
});

let started = false;
let unlisten: (() => void) | null = null;

function errorText(e: unknown): string {
  if (typeof e === 'string') return e;
  if (e instanceof Error) return e.message;
  return String(e);
}

/** 刷新只读状态（`prevent_sleep_get_status` 会同步对账一次并返回最新结果）。 */
async function refresh(): Promise<PreventSleepStatus | null> {
  try {
    const status = await preventSleepApi.getStatus();
    state.status = status;
    state.loaded = true;
    state.error = '';
    return status;
  } catch (e) {
    state.loaded = true;
    state.error = errorText(e);
    return null;
  }
}

/** 启动：订阅后端 `prevent-sleep://updated` 事件并拉取一次当前状态。幂等。 */
async function start(): Promise<void> {
  if (started) return;
  started = true;
  try {
    unlisten = await preventSleepApi.onUpdated((status) => {
      state.status = status;
      state.loaded = true;
      state.error = '';
    });
  } catch {
    unlisten = null;
  }
  await refresh();
}

/** 停止订阅（样式/测试清理用；组件卸载时不会调用，保证状态栏是全局唯一订阅）。 */
function stop(): void {
  if (unlisten) {
    try {
      unlisten();
    } catch {
      // ignore
    }
  }
  unlisten = null;
  started = false;
}

/** 持久化开关并立即生效；返回最新状态，失败时保留旧状态并记录 error。 */
async function setEnabled(enabled: boolean): Promise<PreventSleepStatus | null> {
  if (state.saving) return state.status;
  state.saving = true;
  state.error = '';
  try {
    const status = await preventSleepApi.setEnabled(enabled);
    state.status = status;
    state.loaded = true;
    return status;
  } catch (e) {
    state.error = errorText(e);
    return null;
  } finally {
    state.saving = false;
  }
}

export function usePreventSleepStore() {
  return { state, refresh, start, stop, setEnabled };
}

/** 仅测试用：重置模块级订阅与状态。 */
export function resetPreventSleepStoreForTests(): void {
  stop();
  state.status = null;
  state.loaded = false;
  state.saving = false;
  state.error = '';
}
