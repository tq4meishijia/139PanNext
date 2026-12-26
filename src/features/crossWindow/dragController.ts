import { reactive } from 'vue';
import type {
  DragAction,
  DragBeginResult,
  DragClaimResult,
  DragExecuteResult,
  DragPayloadItem,
} from '../../api/crossWindowDrag';
import { parseIpcError } from '../../utils/error';

/**
 * 内部跨窗口拖拽的前端状态机。
 *
 * 真实跨 WebView 的 HTML5 dataTransfer 在 Tauri/WebView2 下不可携带自定义数据，
 * 因此拖拽只表达“手势”：源窗口通过 Rust 共享会话登记受权 payload，目标窗口凭会话 id 领取
 * 一次性 claim token 并在指针松开后调用明确的动作（下载/复制/移动）。
 * 本文件不依赖任何 DOM，便于在 Vitest（node 环境）下完整测试源/目标状态机。
 */

export const DRAG_ACTION_LABEL: Record<string, string> = { download: '下载', copy: '复制', move: '移动' };

function errorMessage(e: unknown, fallback: string): string {
  const msg = parseIpcError(e).message;
  return msg && msg !== '操作失败，请稍后重试' ? msg : fallback;
}

// ---------------------------------------------------------------------------
// 源窗口状态机
// ---------------------------------------------------------------------------

export type DragSourcePhase = 'idle' | 'arming' | 'pending' | 'claimed' | 'done' | 'error' | 'cancelled' | 'expired';

export interface DragSourceState {
  phase: DragSourcePhase;
  sessionId: string | null;
  itemCount: number;
  ttlMs: number;
  remainingMs: number;
  message: string;
}

export interface DragSourceApi {
  begin(items: DragPayloadItem[]): Promise<DragBeginResult>;
  cancel(sessionId: string): Promise<void>;
}

export function createDragSource(api: DragSourceApi, now: () => number = Date.now) {
  const state = reactive<DragSourceState>({
    phase: 'idle',
    sessionId: null,
    itemCount: 0,
    ttlMs: 0,
    remainingMs: 0,
    message: '',
  });
  let seq = 0;
  let expiresAt = 0;

  const isActive = () => state.phase === 'arming' || state.phase === 'pending' || state.phase === 'claimed';

  async function begin(items: DragPayloadItem[]): Promise<boolean> {
    if (isActive()) return false;
    const my = ++seq;
    state.phase = 'arming';
    state.sessionId = null;
    state.message = '';
    state.itemCount = items.length;
    state.ttlMs = 0;
    state.remainingMs = 0;
    try {
      const res = await api.begin(items);
      if (my !== seq) {
        // 登记完成前已被取消/复位：尽力回收刚登记的会话，避免悬挂。
        void api.cancel(res.sessionId).catch(() => undefined);
        return false;
      }
      state.sessionId = res.sessionId;
      state.ttlMs = res.ttlMs;
      expiresAt = now() + res.ttlMs;
      state.remainingMs = res.ttlMs;
      state.phase = 'pending';
      state.message = '拖到另一窗口的文件区，松开后在那里选择操作';
      return true;
    } catch (e) {
      if (my !== seq) return false;
      state.phase = 'error';
      state.message = errorMessage(e, '无法开始跨窗口拖拽');
      return false;
    }
  }

  function onClaimed(sessionId: string): void {
    if (state.phase === 'pending' && state.sessionId === sessionId) {
      state.phase = 'claimed';
      state.message = '另一窗口已接收，请在接收区松开并选择操作';
    }
  }

  function onReleased(sessionId: string): void {
    if (state.phase === 'claimed' && state.sessionId === sessionId) {
      state.phase = 'pending';
      state.message = '目标窗口已放弃接收，可继续拖到其它窗口';
    }
  }

  function onDone(ev: { sessionId: string; action: string; succeeded: number; failedCount: number; message?: string | null }): boolean {
    if (!state.sessionId || ev.sessionId !== state.sessionId) return false;
    if (state.phase !== 'pending' && state.phase !== 'claimed') return false;
    seq++;
    state.sessionId = null;
    if (ev.action === 'cancelled') {
      state.phase = 'cancelled';
      state.message = ev.message || '目标窗口已取消该会话';
    } else if (ev.succeeded > 0) {
      state.phase = 'done';
      const label = DRAG_ACTION_LABEL[ev.action] || ev.action;
      state.message = `已在另一窗口${label} ${ev.succeeded} 项` + (ev.failedCount > 0 ? `，${ev.failedCount} 项失败` : '');
    } else {
      state.phase = 'error';
      state.message = ev.message || `${DRAG_ACTION_LABEL[ev.action] || ev.action}失败：未完成任何项目`;
    }
    return true;
  }

  function onGone(sessionId: string): boolean {
    if (state.sessionId !== sessionId) return false;
    if (state.phase !== 'pending' && state.phase !== 'claimed') return false;
    seq++;
    state.phase = 'cancelled';
    state.sessionId = null;
    state.message = '拖拽会话已结束';
    return true;
  }

  async function cancel(): Promise<boolean> {
    if (!isActive()) return false;
    const id = state.sessionId;
    seq++;
    state.phase = 'cancelled';
    state.sessionId = null;
    state.message = '已取消拖拽';
    if (id) {
      try {
        await api.cancel(id);
      } catch {
        // 会话可能已被目标窗口消费或自然过期：本地已取消，无需再报错。
      }
    }
    return true;
  }

  function tick(at: number): number {
    if (state.phase !== 'pending' && state.phase !== 'claimed') return state.remainingMs;
    const rem = Math.max(0, expiresAt - at);
    state.remainingMs = rem;
    if (rem <= 0) {
      seq++;
      state.phase = 'expired';
      state.sessionId = null;
      state.message = '拖拽已超时，请重新拖拽';
      return 0;
    }
    return rem;
  }

  function reset(): void {
    seq++;
    state.phase = 'idle';
    state.sessionId = null;
    state.message = '';
    state.remainingMs = 0;
    state.ttlMs = 0;
    state.itemCount = 0;
  }

  return { state, begin, onClaimed, onReleased, onDone, onGone, cancel, tick, reset, isActive };
}

export type DragSourceController = ReturnType<typeof createDragSource>;

// ---------------------------------------------------------------------------
// 目标窗口状态机
// ---------------------------------------------------------------------------

export type DragTargetPhase = 'idle' | 'available' | 'claiming' | 'releasing' | 'claimed' | 'executing' | 'result' | 'error';

export interface DragTargetState {
  phase: DragTargetPhase;
  sessionId: string | null;
  claimToken: string | null;
  items: DragPayloadItem[];
  sourceWindow: string;
  itemCount: number;
  hasDir: boolean;
  remainingMs: number;
  message: string;
  error: string;
  result: DragExecuteResult | null;
}

export interface DragTargetApi {
  claim(sessionId: string): Promise<DragClaimResult>;
  release(sessionId: string, claimToken: string): Promise<void>;
  execute(sessionId: string, claimToken: string, action: DragAction, targetDir: string | null): Promise<DragExecuteResult>;
}

export function createDragTarget(api: DragTargetApi, now: () => number = Date.now) {
  const state = reactive<DragTargetState>({
    phase: 'idle',
    sessionId: null,
    claimToken: null,
    items: [],
    sourceWindow: '',
    itemCount: 0,
    hasDir: false,
    remainingMs: 0,
    message: '',
    error: '',
    result: null,
  });
  let seq = 0;
  let expiresAt = 0;

  function clearSession(): void {
    state.sessionId = null;
    state.claimToken = null;
    state.items = [];
    state.sourceWindow = '';
    state.itemCount = 0;
    state.hasDir = false;
    state.remainingMs = 0;
    state.result = null;
  }

  /** 收到其它窗口广播的待接收会话（源窗口拖拽中）。仅在空闲时接受第一条。 */
  function onPending(ev: { sessionId: string; sourceWindow: string; itemCount: number; hasDir: boolean; ttlMs: number }): boolean {
    if (state.phase !== 'idle' || !ev.sessionId) return false;
    seq++;
    clearSession();
    state.phase = 'available';
    state.sessionId = ev.sessionId;
    state.sourceWindow = ev.sourceWindow;
    state.itemCount = ev.itemCount;
    state.hasDir = ev.hasDir;
    expiresAt = now() + ev.ttlMs;
    state.remainingMs = ev.ttlMs;
    state.error = '';
    state.message = `另一窗口拖来 ${ev.itemCount} 项：把指针移入此区域即可接收`;
    return true;
  }

  /** 指针进入接收区（或点击接收按钮）：领取一次性 claim token。 */
  async function enterZone(): Promise<boolean> {
    if (state.phase !== 'available' || !state.sessionId) return false;
    const my = ++seq;
    const id = state.sessionId;
    state.phase = 'claiming';
    state.error = '';
    try {
      const res = await api.claim(id);
      if (my !== seq) {
        // 领取期间离开接收区/过期：归还已领取的会话，避免占据但不使用。
        void api.release(res.sessionId, res.claimToken).catch(() => undefined);
        return false;
      }
      state.phase = 'claimed';
      state.claimToken = res.claimToken;
      state.items = res.items;
      state.sourceWindow = res.sourceWindow;
      state.itemCount = res.items.length;
      state.hasDir = res.items.some((it) => it.isDir);
      expiresAt = now() + res.ttlMs;
      state.remainingMs = res.ttlMs;
      state.message = '松开鼠标即可选择操作';
      return true;
    } catch (e) {
      if (my !== seq) return false;
      clearSession();
      state.phase = 'error';
      state.error = errorMessage(e, '无法接收拖拽会话');
      state.message = state.error;
      return false;
    }
  }

  /** 指针离开接收区：已领取但未松开时归还会话（回到 pending，其它窗口或后续进入可再次领取）。 */
  async function leaveZone(): Promise<boolean> {
    if (state.phase === 'claiming') {
      // 领取请求尚未返回：递增序号使之后的结果被归还。
      seq++;
      state.phase = 'available';
      state.message = '把指针移入此区域即可接收';
      return true;
    }
    if (state.phase !== 'claimed') return false;
    const id = state.sessionId;
    const token = state.claimToken;
    ++seq;
    state.phase = 'releasing';
    state.claimToken = null;
    state.items = [];
    state.hasDir = false;
    state.message = '正在放弃接收…';
    if (!id || !token) {
      state.phase = 'available';
      state.message = '把指针移入此区域即可接收';
      return true;
    }
    try {
      await api.release(id, token);
      if (state.phase === 'releasing') {
        state.phase = 'available';
        state.remainingMs = Math.max(0, expiresAt - now());
        state.message = '把指针移入此区域即可接收';
      }
      return true;
    } catch (e) {
      if (state.phase !== 'releasing') return false;
      clearSession();
      state.phase = 'error';
      state.error = errorMessage(e, '放弃接收失败');
      state.message = state.error;
      return false;
    }
  }

  /** 用户在接收区明确选择动作：execute 会单次消费会话（无论成功、部分失败还是校验失败后重试都需重新领取）。 */
  async function execute(action: DragAction, targetDir: string | null = null): Promise<boolean> {
    if (state.phase !== 'claimed' || !state.sessionId || !state.claimToken) return false;
    const id = state.sessionId;
    const token = state.claimToken;
    const my = ++seq;
    state.phase = 'executing';
    state.error = '';
    state.message = action === 'download' ? '正在交给下载引擎…' : action === 'copy' ? '正在复制…' : '正在移动…';
    try {
      const res = await api.execute(id, token, action, targetDir);
      if (my !== seq) return false;
      state.result = res;
      state.phase = 'result';
      state.sessionId = null;
      state.claimToken = null;
      const label = DRAG_ACTION_LABEL[res.action] || DRAG_ACTION_LABEL[action] || res.action;
      if (res.succeeded > 0) {
        state.message = `已${label} ${res.succeeded} 项` + (res.failed.length > 0 ? `，${res.failed.length} 项失败` : '');
      } else {
        state.message = res.failed[0]?.error || `${label}失败：未完成任何项目`;
      }
      return res.succeeded > 0;
    } catch (e) {
      if (my !== seq) return false;
      state.phase = 'error';
      state.error = errorMessage(e, '操作失败');
      state.message = state.error;
      state.sessionId = null;
      state.claimToken = null;
      return false;
    }
  }

  function tick(at: number): number {
    if (state.phase !== 'available' && state.phase !== 'claiming' && state.phase !== 'claimed') return state.remainingMs;
    const rem = Math.max(0, expiresAt - at);
    state.remainingMs = rem;
    if (rem <= 0) {
      seq++;
      clearSession();
      state.phase = 'idle';
      state.message = '拖拽会话已过期，请重新从源窗口拖拽';
      return 0;
    }
    return rem;
  }

  /** 源窗口取消或会话被消费后 Rust 广播的 gone 事件。 */
  function onGone(sessionId: string): boolean {
    if (state.sessionId !== sessionId) return false;
    if (state.phase !== 'available' && state.phase !== 'claiming' && state.phase !== 'claimed') return false;
    seq++;
    clearSession();
    state.phase = 'idle';
    state.message = '拖拽会话已结束';
    return true;
  }

  /** 关闭结果/错误提示；仅允许在非活动阶段调用。 */
  function dismiss(): boolean {
    if (state.phase === 'available' || state.phase === 'claiming' || state.phase === 'releasing' || state.phase === 'claimed' || state.phase === 'executing') {
      return false;
    }
    seq++;
    clearSession();
    state.phase = 'idle';
    state.message = '';
    state.error = '';
    return true;
  }

  /** 强制复位（组件卸载或测试）。 */
  function reset(): void {
    seq++;
    clearSession();
    state.phase = 'idle';
    state.message = '';
    state.error = '';
  }

  return { state, onPending, enterZone, leaveZone, execute, tick, onGone, dismiss, reset };
}

export type DragTargetController = ReturnType<typeof createDragTarget>;
