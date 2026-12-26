import { invokeCmd, listenSafe } from './client';

/** 跨窗口拖拽的 IPC 协议类型（与 Rust 侧 src-tauri/src/cross_window.rs 的 camelCase 结构一一对应）。 */

export type DragAction = 'download' | 'copy' | 'move';

export interface DragPayloadItem {
  id: string;
  name: string;
  isDir: boolean;
  size: number;
  /** 当前账户「个人云新版」中的远端路径，例如 /文档/a.txt；仅用于复制/移动，下载只依赖 id。 */
  path: string | null;
}

export interface DragBeginResult {
  sessionId: string;
  ttlMs: number;
}

export interface DragPendingEvent {
  sessionId: string;
  sourceWindow: string;
  itemCount: number;
  hasDir: boolean;
  ttlMs: number;
}

export interface DragClaimResult {
  sessionId: string;
  sourceWindow: string;
  claimToken: string;
  items: DragPayloadItem[];
  ttlMs: number;
}

export interface DragDoneEvent {
  sessionId: string;
  action: string;
  targetWindow: string;
  succeeded: number;
  failedCount: number;
  message?: string | null;
}

export interface DragExecuteResult {
  action: string;
  succeeded: number;
  failed: { path: string; error: string }[];
  gids: string[];
}

export interface DragClaimedEvent {
  sessionId: string;
}

export interface DragGoneEvent {
  sessionId: string;
}

export const DRAG_EVENT = {
  pending: 'cross-window-drag-pending',
  claimed: 'cross-window-drag-claimed',
  released: 'cross-window-drag-released',
  done: 'cross-window-drag-done',
  gone: 'cross-window-drag-gone',
} as const;

export const DRAG_MAX_ITEMS = 50;

export const crossWindowDragApi = {
  openWorkspaceWindow(): Promise<string> {
    return invokeCmd<string>('cross_window_open_workspace_window');
  },
  begin(items: DragPayloadItem[]): Promise<DragBeginResult> {
    return invokeCmd<DragBeginResult>('cross_window_drag_begin', { items });
  },
  claim(sessionId: string): Promise<DragClaimResult> {
    return invokeCmd<DragClaimResult>('cross_window_drag_claim', { sessionId });
  },
  release(sessionId: string, claimToken: string): Promise<void> {
    return invokeCmd<void>('cross_window_drag_release', { sessionId, claimToken });
  },
  cancel(sessionId: string): Promise<void> {
    return invokeCmd<void>('cross_window_drag_cancel', { sessionId });
  },
  execute(sessionId: string, claimToken: string, action: DragAction, targetDir: string | null): Promise<DragExecuteResult> {
    return invokeCmd<DragExecuteResult>('cross_window_drag_execute', {
      sessionId,
      claimToken,
      action,
      targetDir: targetDir ?? null,
    });
  },
};

export { listenSafe };
