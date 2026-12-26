import { invokeCmd, listenSafe } from '../../api/client';
import type { FloatDeps } from './floatController';

/** 悬浮窗控制器的真实 IPC 依赖（invoke 失败会抛后端原始错误串，由控制器转成展示文案）。 */
export const floatDeps: FloatDeps = {
  invoke: invokeCmd,
  listen: listenSafe,
};
