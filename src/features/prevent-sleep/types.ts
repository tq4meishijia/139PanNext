/**
 * F21：传输期间阻止系统空闲休眠的共享类型（与 Rust `PreventSleepStatus` camelCase 对齐）。
 */
export interface PreventSleepStatus {
  /** 用户开关「传输时阻止空闲睡眠」，默认开启并持久化到 settings.json。 */
  enabled: boolean;
  /** 当前平台是否支持（仅 Windows 后端 supported=true）。 */
  supported: boolean;
  /** 'windows' | 'noop' */
  platform: string;
  /** 按任务状态与开关判定的期望状态。 */
  desired: boolean;
  /** 平台当前是否确实正在阻止（desired 且管理线程已确认生效）。 */
  inhibiting: boolean;
  activeUploads: number;
  activeDownloads: number;
  activeTotal: number;
  /** 面向用户的说明（活动数量、已关闭、不支持、失败原因等）。 */
  reason: string;
  lastError: string | null;
  updatedAtMs: number;
}

/** 由后端 `prevent-sleep://updated` 事件推送、或命令返回值刷新。 */
export const PREVENT_SLEEP_UPDATED_EVENT = 'prevent-sleep://updated';
