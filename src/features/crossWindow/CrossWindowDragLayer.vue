<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { Check, CircleAlert, Copy, Download, GripVertical, Move } from '@lucide/vue';
import {
  DRAG_EVENT,
  listenSafe,
  type DragAction,
  type DragClaimedEvent,
  type DragDoneEvent,
  type DragGoneEvent,
  type DragPendingEvent,
} from '../../api/crossWindowDrag';
import { dragSource, dragTarget } from './dragGesture';
import { useFilesStore } from '../../stores/files';
import { useUiStore } from '../../stores/ui';

/**
 * 跨窗口拖拽的 UI 层：源窗口状态胶囊 + 目标窗口接收区。
 * 事件全部来自 Rust 共享会话（受权 payload / claim token / 单次消费），不依赖 HTML5 dataTransfer。
 */

const files = useFilesStore();
const ui = useUiStore();
const zoneEl = ref<HTMLElement | null>(null);
const dropped = ref(false);
const pendingConfirm = ref<null | 'copy' | 'move'>(null);

let unlisteners: Array<() => void> = [];
let timer: ReturnType<typeof setInterval> | null = null;
let disposed = false;

const sourceVisible = computed(() => dragSource.state.phase !== 'idle');
const targetVisible = computed(() => dragTarget.state.phase !== 'idle');
const isSourceActive = computed(() => dragSource.state.phase === 'pending' || dragSource.state.phase === 'claimed');
const sourceCountdown = computed(() => Math.max(0, Math.ceil(dragSource.state.remainingMs / 1000)));
const targetCountdown = computed(() => Math.max(0, Math.ceil(dragTarget.state.remainingMs / 1000)));
const itemsPreview = computed(() => dragTarget.state.items.slice(0, 6));
const itemsMore = computed(() => Math.max(0, dragTarget.state.items.length - itemsPreview.value.length));
const canDownload = computed(() => dragTarget.state.items.length > 0 && dragTarget.state.items.every((it) => !it.isDir));
const canTransfer = computed(
  () =>
    dragTarget.state.items.length > 0 &&
    files.canWrite.value &&
    files.state.domain === 'personal_new' &&
    ui.state.activeSection === 'files',
);
const transferDisabledReason = computed(() => {
  if (!files.canWrite.value || files.state.domain !== 'personal_new') {
    return '复制/移动仅支持当前账号的「个人云新版」目录；请把接收窗口切到个人云新版的文件页。';
  }
  if (ui.state.activeSection !== 'files') {
    return '请先把接收窗口切回文件页，并进入可写的目标目录。';
  }
  return '';
});

watch(
  () => dragTarget.state.phase,
  (p) => {
    if (p !== 'claimed') pendingConfirm.value = null;
    if (p === 'idle' || p === 'available') dropped.value = false;
  },
);

function onZoneEnter() {
  if (dragTarget.state.phase === 'available') void dragTarget.enterZone();
}

function onZoneLeave() {
  if (dragTarget.state.phase === 'claimed' && !dropped.value) void dragTarget.leaveZone();
}

function onWindowPointerMove(e: PointerEvent) {
  if (dragTarget.state.phase !== 'available') return;
  const el = zoneEl.value;
  if (el && e.target instanceof Node && el.contains(e.target)) void dragTarget.enterZone();
}

function onWindowPointerUp(e: PointerEvent) {
  if (dragTarget.state.phase !== 'claimed' || dropped.value) return;
  const el = zoneEl.value;
  if (!el) return;
  const r = el.getBoundingClientRect();
  const inside = e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom;
  if (inside) {
    dropped.value = true;
    pendingConfirm.value = null;
  }
}

async function runAction(action: DragAction, targetDir: string | null) {
  pendingConfirm.value = null;
  const ok = await dragTarget.execute(action, targetDir);
  // 只要后端报告有成功项就刷新当前视图（下载进入全局下载队列，也刷新当前列表以反映变化）。
  if (ok) void files.refresh();
}

function requestTransfer(action: 'copy' | 'move') {
  if (!canTransfer.value) return;
  pendingConfirm.value = action;
}

function confirmTransfer() {
  const action = pendingConfirm.value;
  if (!action) return;
  void runAction(action, files.currentPath.value);
}

async function abandonClaim() {
  pendingConfirm.value = null;
  await dragTarget.leaveZone();
  if (dragTarget.state.phase === 'available') dragTarget.reset();
}

function dismissTarget() {
  dragTarget.dismiss();
}

onMounted(async () => {
  const register = async () => {
    const u = await Promise.all([
      listenSafe<DragPendingEvent>(DRAG_EVENT.pending, (ev) => {
        dragTarget.onPending(ev);
      }),
      listenSafe<DragClaimedEvent>(DRAG_EVENT.claimed, (ev) => {
        dragSource.onClaimed(ev.sessionId);
      }),
      listenSafe<{ sessionId: string }>(DRAG_EVENT.released, (ev) => {
        dragSource.onReleased(ev.sessionId);
      }),
      listenSafe<DragDoneEvent>(DRAG_EVENT.done, (ev) => {
        dragSource.onDone(ev);
      }),
      listenSafe<DragGoneEvent>(DRAG_EVENT.gone, (ev) => {
        dragSource.onGone(ev.sessionId);
        dragTarget.onGone(ev.sessionId);
      }),
    ]);
    if (disposed) {
      u.forEach((fn) => fn());
      return;
    }
    unlisteners = u;
  };
  void register();
  window.addEventListener('pointermove', onWindowPointerMove, true);
  window.addEventListener('pointerup', onWindowPointerUp, true);
  timer = setInterval(() => {
    const now = Date.now();
    dragSource.tick(now);
    dragTarget.tick(now);
  }, 250);
});

onBeforeUnmount(() => {
  disposed = true;
  unlisteners.forEach((fn) => fn());
  unlisteners = [];
  window.removeEventListener('pointermove', onWindowPointerMove, true);
  window.removeEventListener('pointerup', onWindowPointerUp, true);
  if (timer) clearInterval(timer);
  timer = null;
});
</script>

<template>
  <div
    v-if="sourceVisible"
    class="cw-source"
    :class="`cw-phase-${dragSource.state.phase}`"
    data-testid="cross-window-source-pill"
    role="status"
    aria-live="polite"
  >
    <GripVertical :size="15" class="cw-source-icon" aria-hidden="true" />
    <div class="cw-source-text">
      <div class="cw-source-title">跨窗口拖拽 · {{ dragSource.state.itemCount }} 项</div>
      <div class="cw-source-msg">
        {{ dragSource.state.message }}<template v-if="isSourceActive"> · {{ sourceCountdown }} 秒后过期</template>
      </div>
    </div>
    <button
      v-if="isSourceActive"
      type="button"
      class="cw-btn cw-btn-onpill"
      data-testid="drag-source-cancel"
      @click="dragSource.cancel()"
    >取消拖拽</button>
    <button
      v-else
      type="button"
      class="cw-btn cw-btn-onpill"
      data-testid="drag-source-dismiss"
      @click="dragSource.reset()"
    >关闭</button>
  </div>

  <div
    v-if="targetVisible"
    ref="zoneEl"
    class="cw-dropzone"
    :class="[`cw-tphase-${dragTarget.state.phase}`, { 'cw-dropzone-ready': dragTarget.state.phase === 'available' || dragTarget.state.phase === 'claiming' || dragTarget.state.phase === 'releasing' }]"
    data-testid="cross-window-dropzone"
    role="region"
    aria-label="跨窗口接收区"
    @pointerenter="onZoneEnter"
    @pointerleave="onZoneLeave"
  >
    <template v-if="dragTarget.state.phase === 'available' || dragTarget.state.phase === 'claiming' || dragTarget.state.phase === 'releasing'">
      <div class="cw-head">
        <GripVertical :size="16" aria-hidden="true" />
        <span class="cw-title">接收另一窗口的文件</span>
        <span class="cw-count">{{ targetCountdown }} 秒</span>
      </div>
      <p class="cw-desc" data-testid="drag-target-message">{{ dragTarget.state.message }}</p>
      <p class="cw-hint">
        来源窗口 {{ dragTarget.state.sourceWindow }} · {{ dragTarget.state.itemCount }} 项<template v-if="dragTarget.state.hasDir">（含文件夹）</template>
      </p>
      <div class="cw-actions">
        <button type="button" class="cw-btn" data-testid="drag-target-ignore" @click="dragTarget.reset()">忽略</button>
      </div>
    </template>

    <template v-else-if="dragTarget.state.phase === 'claimed'">
      <div class="cw-head">
        <GripVertical :size="16" aria-hidden="true" />
        <span class="cw-title">已接收 {{ dragTarget.state.items.length }} 项</span>
        <span class="cw-count">{{ targetCountdown }} 秒</span>
      </div>
      <p class="cw-desc" :class="{ 'cw-attention': dropped }">
        {{ dropped ? '已放置：请选择要对这些项目执行的操作' : dragTarget.state.message }}
      </p>
      <ul class="cw-items">
        <li v-for="it in itemsPreview" :key="it.id">
          <span class="cw-item-name">{{ it.name }}</span>
          <span class="cw-item-kind">{{ it.isDir ? '文件夹' : '文件' }}</span>
        </li>
        <li v-if="itemsMore > 0" class="cw-item-more">… 另有 {{ itemsMore }} 项</li>
      </ul>
      <template v-if="dropped">
        <div v-if="pendingConfirm" class="cw-confirm" data-testid="drag-confirm-box">
          <div class="cw-confirm-text">
            确认{{ pendingConfirm === 'copy' ? '复制' : '移动' }}这 {{ dragTarget.state.items.length }} 项到「{{ files.currentPath.value }}」？
            <template v-if="pendingConfirm === 'move'">移动会改变云盘中的原位置（应用不会删除本地文件）。</template>
          </div>
          <div class="cw-actions">
            <button type="button" class="cw-btn cw-btn-primary" data-testid="drag-confirm" @click="confirmTransfer()">
              确认{{ pendingConfirm === 'copy' ? '复制' : '移动' }}
            </button>
            <button type="button" class="cw-btn" data-testid="drag-confirm-cancel" @click="pendingConfirm = null">取消</button>
          </div>
        </div>
        <template v-else>
          <div class="cw-actions">
            <button
              type="button"
              class="cw-btn cw-btn-primary"
              data-testid="drag-action-download"
              :disabled="!canDownload"
              :title="canDownload ? '把文件加入本窗口的全局下载队列（不下载文件夹）' : '包含文件夹，无法直接下载'"
              @click="runAction('download', null)"
            >
              <Download :size="14" aria-hidden="true" /> 下载到本机
            </button>
            <button
              type="button"
              class="cw-btn"
              data-testid="drag-action-copy"
              :disabled="!canTransfer"
              :title="transferDisabledReason || `复制到 ${files.currentPath.value}`"
              @click="requestTransfer('copy')"
            >
              <Copy :size="14" aria-hidden="true" /> 复制到当前目录
            </button>
            <button
              type="button"
              class="cw-btn"
              data-testid="drag-action-move"
              :disabled="!canTransfer"
              :title="transferDisabledReason || `移动到 ${files.currentPath.value}`"
              @click="requestTransfer('move')"
            >
              <Move :size="14" aria-hidden="true" /> 移动到当前目录
            </button>
          </div>
          <p v-if="!canDownload" class="cw-note">下载动作仅支持文件；文件夹可复制/移动到目标目录，或先打包下载。</p>
          <p v-if="!canTransfer" class="cw-note">{{ transferDisabledReason }}</p>
          <div class="cw-actions">
            <button type="button" class="cw-btn cw-btn-quiet" data-testid="drag-abandon" @click="abandonClaim()">放弃接收</button>
          </div>
        </template>
      </template>
    </template>

    <template v-else-if="dragTarget.state.phase === 'executing'">
      <div class="cw-head">
        <span class="cw-title">正在处理…</span>
      </div>
      <p class="cw-desc" data-testid="drag-target-message">{{ dragTarget.state.message }}</p>
    </template>

    <template v-else-if="dragTarget.state.phase === 'result'">
      <div class="cw-head">
        <Check :size="16" class="cw-ok" aria-hidden="true" />
        <span class="cw-title">跨窗口操作结果</span>
      </div>
      <p class="cw-desc" data-testid="drag-result-message">{{ dragTarget.state.message }}</p>
      <ul v-if="dragTarget.state.result && dragTarget.state.result.failed.length" class="cw-items cw-failed">
        <li v-for="(f, i) in dragTarget.state.result.failed.slice(0, 5)" :key="i">{{ f.path }}：{{ f.error }}</li>
      </ul>
      <p
        v-if="dragTarget.state.result && dragTarget.state.result.action === 'download' && dragTarget.state.result.gids.length"
        class="cw-hint"
      >已加入下载队列，可在「下载管理」查看进度。</p>
      <div class="cw-actions">
        <button type="button" class="cw-btn cw-btn-primary" data-testid="drag-result-dismiss" @click="dismissTarget()">完成</button>
      </div>
    </template>

    <template v-else>
      <div class="cw-head">
        <CircleAlert :size="16" class="cw-warn" aria-hidden="true" />
        <span class="cw-title">跨窗口操作未完成</span>
      </div>
      <p class="cw-desc" data-testid="drag-error-message">{{ dragTarget.state.message }}</p>
      <div class="cw-actions">
        <button type="button" class="cw-btn cw-btn-primary" data-testid="drag-error-dismiss" @click="dismissTarget()">关闭</button>
      </div>
    </template>
  </div>
</template>

<style scoped>
.cw-source {
  position: fixed;
  top: 46px;
  left: 50%;
  transform: translateX(-50%);
  z-index: 1900;
  display: flex;
  align-items: center;
  gap: 10px;
  max-width: min(560px, calc(100vw - 32px));
  padding: 9px 12px;
  border-radius: var(--radius-md);
  border: 1px solid var(--border-subtle);
  background: var(--surface);
  color: var(--ink);
  box-shadow: 0 10px 28px rgba(0, 0, 0, 0.18);
  font-size: var(--text-sm);
}
.cw-source-icon {
  flex-shrink: 0;
  color: var(--accent);
}
.cw-source-text {
  min-width: 0;
}
.cw-source-title {
  font-weight: 600;
  line-height: 1.35;
}
.cw-source-msg {
  font-size: var(--text-xs);
  color: var(--muted);
  line-height: 1.45;
}
.cw-phase-done .cw-source-icon,
.cw-phase-done .cw-source-title {
  color: var(--success);
}
.cw-phase-error .cw-source-icon,
.cw-phase-error .cw-source-title,
.cw-phase-expired .cw-source-icon {
  color: var(--danger);
}
.cw-dropzone {
  position: fixed;
  right: 20px;
  bottom: 48px;
  z-index: 1900;
  width: 400px;
  max-width: calc(100vw - 32px);
  max-height: calc(100vh - 120px);
  overflow-y: auto;
  padding: 14px;
  border-radius: var(--radius-md);
  border: 1px solid var(--border-subtle);
  background: var(--surface);
  color: var(--ink);
  box-shadow: 0 16px 40px rgba(0, 0, 0, 0.22);
  font-size: var(--text-sm);
}
.cw-dropzone-ready {
  border: 1.5px dashed var(--accent);
  background: var(--accent-soft);
}
.cw-head {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 6px;
}
.cw-title {
  flex: 1;
  min-width: 0;
  font-weight: 600;
  color: var(--ink);
}
.cw-count {
  flex-shrink: 0;
  font-size: var(--text-xs);
  color: var(--muted);
  font-variant-numeric: tabular-nums;
}
.cw-desc {
  margin: 0 0 6px;
  line-height: 1.5;
  color: var(--ink);
}
.cw-attention {
  color: var(--accent-ink);
  font-weight: 500;
}
.cw-hint,
.cw-note {
  margin: 4px 0 0;
  font-size: var(--text-xs);
  color: var(--muted);
  line-height: 1.55;
}
.cw-items {
  list-style: none;
  margin: 8px 0;
  padding: 6px 8px;
  max-height: 132px;
  overflow-y: auto;
  border-radius: var(--radius-sm);
  background: var(--surface-inset);
  border: 1px solid var(--border-subtle);
}
.cw-items li {
  display: flex;
  justify-content: space-between;
  gap: 10px;
  padding: 2px 0;
  font-size: var(--text-xs);
  line-height: 1.55;
}
.cw-item-name {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.cw-item-kind,
.cw-item-more {
  flex-shrink: 0;
  color: var(--muted);
}
.cw-failed {
  color: var(--danger);
  display: block;
}
.cw-failed li {
  display: block;
  white-space: normal;
  word-break: break-all;
}
.cw-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 10px;
}
.cw-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 28px;
  padding: 0 10px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--border-subtle);
  background: var(--surface);
  color: var(--ink);
  font: inherit;
  font-size: var(--text-xs);
  cursor: pointer;
  white-space: nowrap;
}
.cw-btn:hover:not(:disabled) {
  background: var(--surface-hover);
}
.cw-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}
.cw-btn-primary {
  background: var(--accent);
  border-color: var(--accent);
  color: #fff;
  font-weight: 500;
}
.cw-btn-primary:hover:not(:disabled) {
  background: var(--accent);
  filter: brightness(1.06);
}
.cw-btn-quiet {
  border-color: transparent;
  background: transparent;
  color: var(--muted);
}
.cw-btn-onpill {
  flex-shrink: 0;
}
.cw-confirm {
  margin-top: 8px;
  padding: 9px 10px;
  border-radius: var(--radius-sm);
  background: var(--surface-inset);
  border: 1px solid var(--border-subtle);
}
.cw-confirm-text {
  line-height: 1.55;
  font-size: var(--text-xs);
}
.cw-ok {
  color: var(--success);
}
.cw-warn {
  color: var(--danger);
}
</style>
