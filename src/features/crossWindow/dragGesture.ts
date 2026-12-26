import { crossWindowDragApi, type DragPayloadItem } from '../../api/crossWindowDrag';
import { createDragSource, createDragTarget } from './dragController';

/** 每个窗口（WebView）各持有一份：拖动源状态 + 接收区状态。 */
export const dragSource = createDragSource(crossWindowDragApi, Date.now);
export const dragTarget = createDragTarget(crossWindowDragApi, Date.now);

const MOVE_THRESHOLD_PX = 8;

let gestureCleanup: (() => void) | null = null;

/**
 * 从文件行的拖拽手柄按下指针开始跟踪：
 * - 移动超过阈值才登记会话（避免普通点击误触发）；
 * - 未离开源窗口（指针在窗口内松开）→ 取消本次拖拽；
 * - 指针移出源窗口时 WebView 通常收不到 pointerup，会话保持 pending 等目标窗口领取（或 TTL 到期/取消）。
 *
 * 注意：这里不使用 setPointerCapture 也不依赖 HTML5 dragstart/dataTransfer —— 真实跨 WebView
 * 指针手势在目标窗口上由操作系统命中测试决定，本函数仅驱动源窗口侧的会话登记/撤回。
 */
export function startPointerGesture(items: DragPayloadItem[], ev: PointerEvent): boolean {
  if (gestureCleanup || dragSource.isActive()) return false;
  if (ev.button !== 0 || items.length === 0) return false;

  const startX = ev.screenX;
  const startY = ev.screenY;
  let started = false;
  let releasedInside = false;

  const cleanup = () => {
    window.removeEventListener('pointermove', onMove, true);
    window.removeEventListener('pointerup', onUp, true);
    window.removeEventListener('pointercancel', onCancel, true);
    window.removeEventListener('keydown', onKey, true);
    window.removeEventListener('blur', onCancel);
    gestureCleanup = null;
  };

  const onMove = (e: PointerEvent) => {
    if (started) return;
    if (Math.hypot(e.screenX - startX, e.screenY - startY) < MOVE_THRESHOLD_PX) return;
    started = true;
    void dragSource.begin(items).then((ok) => {
      // 指针在登记完成前已松开：等会话建立后立刻撤回，避免悬挂。
      if (ok && releasedInside) void dragSource.cancel();
    });
  };

  const onUp = (e: PointerEvent) => {
    cleanup();
    if (!started) return;
    if (!dragSource.state.sessionId) {
      releasedInside = true;
      return;
    }
    const inside = e.clientX >= 0 && e.clientY >= 0 && e.clientX <= window.innerWidth && e.clientY <= window.innerHeight;
    if (inside && dragSource.state.phase === 'pending') void dragSource.cancel();
  };

  const onCancel = () => {
    cleanup();
    // 手势被系统取消（例如窗口失焦）：若已登记且尚未被领取则撤回。
    if (dragSource.state.phase === 'pending') void dragSource.cancel();
  };

  const onKey = (e: KeyboardEvent) => {
    if (e.key !== 'Escape') return;
    if (dragSource.state.phase === 'pending' || dragSource.state.phase === 'claimed') {
      e.preventDefault();
      void dragSource.cancel();
    }
  };

  gestureCleanup = cleanup;
  window.addEventListener('pointermove', onMove, true);
  window.addEventListener('pointerup', onUp, true);
  window.addEventListener('pointercancel', onCancel, true);
  window.addEventListener('keydown', onKey, true);
  window.addEventListener('blur', onCancel);
  return true;
}
