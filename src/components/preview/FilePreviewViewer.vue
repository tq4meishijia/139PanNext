<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue';
import {
  Download,
  ExternalLink,
  FileQuestion,
  LoaderCircle,
  Maximize,
  Minus,
  Plus,
  RefreshCw,
  TriangleAlert,
  X,
} from '@lucide/vue';
import { usePreviewStore, previewViewOf } from '../../stores/preview';
import { useFilesStore } from '../../stores/files';
import { useUiStore } from '../../stores/ui';
import { openExternal } from '../../api/client';
import { fmtSize } from '../../utils/format';
import FileTypeIcon from '../file/FileTypeIcon.vue';

const preview = usePreviewStore();
const files = useFilesStore();
const ui = useUiStore();

const rootRef = ref<HTMLElement | null>(null);

const view = computed(() => previewViewOf(preview.state));
const info = computed(() => preview.state.info);
const itemName = computed(() => preview.state.item?.name || info.value?.name || '文件');
const kindLabel = computed(() => {
  const kind = info.value?.kind;
  switch (kind) {
    case 'image': return '图片';
    case 'audio': return '音频';
    case 'video': return '视频';
    case 'pdf': return 'PDF 文档';
    case 'text': return '文本';
    case 'office': return 'Office / WPS 文档';
    case 'unsupported': return '不支持预览的类型';
    default: return '';
  }
});
const unavailableText = computed(
  () => info.value?.reason || '该文件暂不支持应用内预览，请下载后使用本地应用打开。',
);
const textLimitLabel = computed(() => fmtSize(info.value?.maxBytes || 0));

/** 图片缩放：fit=适应窗口，其它为按原始尺寸乘以倍数的可滚动查看。 */
const zoomed = ref(false);
const imageScale = ref(1);
const natural = reactive({ w: 0, h: 0 });
const imageStyle = computed(() => {
  if (zoomed.value && natural.w > 0) {
    return {
      width: `${Math.max(1, Math.round(natural.w * imageScale.value))}px`,
      height: 'auto',
      maxWidth: 'none',
      maxHeight: 'none',
    };
  }
  return { maxWidth: '100%', maxHeight: '100%', width: 'auto', height: 'auto' };
});

/** 已拿到地址但浏览器加载/解码失败（地址过期、格式不受支持等）。 */
const assetError = ref('');

function onImageLoad(e: Event) {
  const img = e.target as HTMLImageElement | null;
  if (!img) return;
  natural.w = img.naturalWidth || 0;
  natural.h = img.naturalHeight || 0;
}
function onAssetError() {
  assetError.value =
    view.value === 'image'
      ? '图片加载失败：可能预览地址已过期或图片格式不受支持。可重试、下载到本地或稍后再试。'
      : '媒体加载失败：可能预览地址已过期，或该文件的编码格式不受当前 WebView 支持。可重试或下载到本地播放。';
}
function zoomIn() {
  zoomed.value = true;
  imageScale.value = Math.min(8, Math.round((imageScale.value + 0.25) * 100) / 100);
}
function zoomOut() {
  zoomed.value = true;
  imageScale.value = Math.max(0.1, Math.round((imageScale.value - 0.25) * 100) / 100);
}
function fitImage() {
  zoomed.value = false;
  imageScale.value = 1;
}
function actualSize() {
  zoomed.value = true;
  imageScale.value = 1;
}

function retryPreview() {
  assetError.value = '';
  if (view.value === 'loading') return;
  preview.retry();
}

function downloadCurrent() {
  const item = preview.state.item;
  if (!item) return;
  if (files.isShareView.value) void files.downloadShareSelected([item]);
  else void files.downloadFiles([item]);
}

async function openInBrowser() {
  const url = info.value?.url;
  if (!url) return;
  try {
    await openExternal(url);
  } catch {
    ui.pushToast({ type: 'error', message: '无法在系统浏览器中打开该预览地址' });
  }
}

// ---------- 焦点管理 / 滚动锁定 / 焦点陷阱 ----------
let previouslyFocused: HTMLElement | null = null;
let previousBodyOverflow = '';

function focusableElements(): HTMLElement[] {
  const root = rootRef.value;
  if (!root) return [];
  return Array.from(
    root.querySelectorAll<HTMLElement>(
      'button:not([disabled]), a[href], video[controls], audio[controls], iframe, input:not([disabled]), [tabindex]:not([tabindex="-1"])',
    ),
  );
}

function onKeydown(e: KeyboardEvent) {
  if (!preview.state.open) return;
  // 模态期间拦截全局快捷键（F5/Backspace/Alt+方向等），不影响焦点元素自身的默认行为。
  e.stopImmediatePropagation();
  if (e.key === 'Escape') {
    e.preventDefault();
    preview.close();
    return;
  }
  if (e.key !== 'Tab') return;
  const els = focusableElements();
  const root = rootRef.value;
  if (!root || !els.length) {
    e.preventDefault();
    root?.focus();
    return;
  }
  const first = els[0];
  const last = els[els.length - 1];
  const active = document.activeElement as HTMLElement | null;
  if (e.shiftKey) {
    if (!active || active === first || active === root || !root.contains(active)) {
      e.preventDefault();
      last.focus();
    }
  } else if (!active || active === last || active === root || !root.contains(active)) {
    e.preventDefault();
    first.focus();
  }
}

watch(
  () => preview.state.open,
  async (isOpen, wasOpen) => {
    if (isOpen) {
      const active = document.activeElement;
      previouslyFocused = active instanceof HTMLElement ? active : null;
      previousBodyOverflow = document.body.style.overflow;
      document.body.style.overflow = 'hidden';
      await nextTick();
      if (preview.state.open) rootRef.value?.focus();
    } else if (wasOpen) {
      document.body.style.overflow = previousBodyOverflow;
      const target = previouslyFocused;
      previouslyFocused = null;
      if (target && document.contains(target)) target.focus();
    }
  },
);

// 换文件 / 重试返回新地址时，重置查看器的本地缩放和资源错误。
watch(
  () => [info.value?.url || '', info.value?.text || '', info.value?.kind || ''] as const,
  () => {
    assetError.value = '';
    fitImage();
    natural.w = 0;
    natural.h = 0;
  },
);

onMounted(() => {
  window.addEventListener('keydown', onKeydown, true);
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeydown, true);
  if (preview.state.open) {
    document.body.style.overflow = previousBodyOverflow;
    preview.close();
  }
});
</script>

<template>
  <div
    v-if="preview.state.open"
    ref="rootRef"
    class="preview-overlay"
    data-testid="preview-viewer"
    role="dialog"
    aria-modal="true"
    :aria-label="`文件预览：${itemName}`"
    tabindex="-1"
    @mousedown.self="preview.close()"
  >
    <div class="preview-panel" @mousedown.stop>
      <header class="preview-head">
        <div class="preview-title">
          <FileTypeIcon :name="itemName" :is-dir="false" :size="18" />
          <span class="preview-name" data-testid="preview-name" :title="itemName">{{ itemName }}</span>
          <span v-if="kindLabel" class="preview-meta" data-testid="preview-kind">{{ kindLabel }}</span>
          <span v-if="preview.state.item && preview.state.item.size > 0" class="preview-meta">{{ fmtSize(preview.state.item.size) }}</span>
        </div>
        <div class="preview-tools">
          <template v-if="view === 'image' && !assetError">
            <button type="button" class="pv-icon-btn" data-testid="preview-zoom-out" aria-label="缩小图片" title="缩小" :disabled="zoomed && imageScale <= 0.1" @click="zoomOut">
              <Minus :size="16" />
            </button>
            <button type="button" class="pv-text-btn" data-testid="preview-zoom-value" title="当前缩放" aria-live="polite">{{ zoomed ? `${Math.round(imageScale * 100)}%` : '适应' }}</button>
            <button type="button" class="pv-icon-btn" data-testid="preview-zoom-in" aria-label="放大图片" title="放大" :disabled="zoomed && imageScale >= 8" @click="zoomIn">
              <Plus :size="16" />
            </button>
            <button type="button" class="pv-text-btn" data-testid="preview-zoom-fit" title="适应窗口" @click="fitImage">
              <Maximize :size="14" /> 适应
            </button>
            <button type="button" class="pv-text-btn" data-testid="preview-zoom-actual" title="按原始尺寸（100%）显示" @click="actualSize">1:1</button>
          </template>
          <button
            v-if="info && info.mode !== 'none'"
            type="button"
            class="pv-text-btn"
            data-testid="preview-download"
            title="下载到本地"
            @click="downloadCurrent"
          >
            <Download :size="14" /> 下载
          </button>
          <button
            type="button"
            class="pv-icon-btn pv-close"
            data-testid="preview-close"
            aria-label="关闭预览（Esc）"
            title="关闭 (Esc)"
            @click="preview.close()"
          >
            <X :size="18" />
          </button>
        </div>
      </header>

      <div class="preview-body">
        <div v-if="view === 'loading'" class="pv-state" data-testid="preview-loading" role="status" aria-live="polite">
          <LoaderCircle :size="28" class="spin" />
          <p class="pv-msg">正在获取预览…</p>
        </div>

        <div v-else-if="view === 'error'" class="pv-state" data-testid="preview-error" role="alert">
          <TriangleAlert :size="28" />
          <p class="pv-msg">{{ preview.state.error }}</p>
          <div class="pv-actions">
            <button type="button" class="btn btn-primary" data-testid="preview-retry" @click="retryPreview">
              <RefreshCw :size="14" /> 重试
            </button>
            <button type="button" class="btn" data-testid="preview-download-fallback" @click="downloadCurrent">
              <Download :size="14" /> 下载文件
            </button>
          </div>
        </div>

        <div v-else-if="view === 'unavailable'" class="pv-state" data-testid="preview-unsupported" role="note">
          <FileQuestion :size="30" />
          <p class="pv-title" data-testid="preview-unsupported-title">暂不支持应用内预览</p>
          <p class="pv-msg" data-testid="preview-unsupported-reason">{{ unavailableText }}</p>
          <div class="pv-actions">
            <button type="button" class="btn btn-primary" data-testid="preview-download-unsupported" @click="downloadCurrent">
              <Download :size="14" /> 下载文件
            </button>
            <button type="button" class="btn" @click="preview.close()">关闭</button>
          </div>
        </div>

        <div v-else-if="assetError" class="pv-state" data-testid="preview-asset-error" role="alert">
          <TriangleAlert :size="28" />
          <p class="pv-msg">{{ assetError }}</p>
          <div class="pv-actions">
            <button type="button" class="btn btn-primary" data-testid="preview-retry" @click="retryPreview">
              <RefreshCw :size="14" /> 重试
            </button>
            <button type="button" class="btn" data-testid="preview-download-fallback" @click="downloadCurrent">
              <Download :size="14" /> 下载文件
            </button>
            <button
              v-if="info?.url && (view === 'video' || view === 'audio' || view === 'image')"
              type="button"
              class="btn"
              data-testid="preview-open-external"
              @click="openInBrowser"
            >
              <ExternalLink :size="14" /> 用系统浏览器打开
            </button>
          </div>
        </div>

        <div v-else-if="view === 'image' && info?.url" class="image-wrap" data-testid="preview-image">
          <img
            :src="info.url"
            :alt="itemName"
            :style="imageStyle"
            draggable="false"
            data-testid="preview-image-el"
            @load="onImageLoad"
            @error="onAssetError"
          />
        </div>

        <div v-else-if="view === 'audio' && info?.url" class="audio-wrap" data-testid="preview-audio">
          <FileTypeIcon :name="itemName" :is-dir="false" :size="56" />
          <p class="pv-title">{{ itemName }}</p>
          <audio
            :src="info.url"
            controls
            preload="metadata"
            data-testid="preview-audio-el"
            @error="onAssetError"
          >
            当前环境不支持内嵌音频播放，请下载后使用本地播放器打开。
          </audio>
          <p class="pv-hint">音频由 WebView 原生播放器解码，实际可播放格式取决于系统 WebView。</p>
        </div>

        <div v-else-if="view === 'video' && info?.url" class="video-wrap" data-testid="preview-video">
          <video
            :src="info.url"
            controls
            preload="metadata"
            playsinline
            data-testid="preview-video-el"
            @error="onAssetError"
          >
            当前环境不支持内嵌视频播放，请下载后使用本地播放器打开。
          </video>
          <p class="pv-hint">视频由 WebView 原生播放器解码，实际可播放格式取决于系统 WebView。</p>
        </div>

        <div v-else-if="view === 'pdf' && info?.url" class="pdf-wrap" data-testid="preview-pdf">
          <iframe
            :src="info.url"
            class="pdf-frame"
            :title="`PDF 预览：${itemName}`"
            data-testid="preview-pdf-frame"
          ></iframe>
          <div class="pv-hint pdf-hint">
            <span>内嵌 PDF 依赖 WebView 的 PDF 支持；若空白或无法显示，可重试或用系统浏览器打开。</span>
            <button type="button" class="pv-text-btn" data-testid="preview-open-external" @click="openInBrowser">
              <ExternalLink :size="14" /> 用系统浏览器打开
            </button>
          </div>
        </div>

        <div v-else-if="view === 'text' && info" class="text-wrap" data-testid="preview-text-view">
          <div v-if="info.truncated" class="pv-banner" data-testid="preview-text-truncated" role="note">
            文件内容超过预览上限，仅显示前 {{ textLimitLabel }} 内容。
          </div>
          <div v-if="info.lossy" class="pv-banner" data-testid="preview-text-lossy" role="note">
            文件可能不是有效的 UTF-8 编码，无法识别的字节已替换为 U+FFFD（）。
          </div>
          <pre class="text-pre" data-testid="preview-text" tabindex="0">{{ info.text }}</pre>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.preview-overlay {
  position: fixed;
  inset: 0;
  z-index: var(--z-modal);
  display: flex;
  padding: 24px;
  background: rgba(15, 23, 42, 0.62);
  outline: none;
}
.preview-panel {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  background: var(--surface);
  color: var(--ink);
  border: 1px solid var(--border);
  border-radius: 12px;
  box-shadow: var(--shadow-lg);
}
.preview-head {
  flex: none;
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 10px 14px;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--surface);
}
.preview-title {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 8px;
}
.preview-name {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 14px;
  font-weight: 600;
  color: var(--ink);
}
.preview-meta {
  flex: none;
  padding: 1px 8px;
  border-radius: 999px;
  background: var(--surface-inset);
  color: var(--muted);
  font-size: 12px;
  line-height: 20px;
}
.preview-tools {
  flex: none;
  display: flex;
  align-items: center;
  gap: 4px;
}
.pv-icon-btn,
.pv-text-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 4px;
  height: 30px;
  border: 1px solid transparent;
  border-radius: 7px;
  background: transparent;
  color: var(--ink-secondary);
  font-size: 12px;
  cursor: pointer;
}
.pv-icon-btn {
  width: 30px;
}
.pv-text-btn {
  padding: 0 8px;
}
.pv-icon-btn:hover:not(:disabled),
.pv-text-btn:hover:not(:disabled) {
  background: var(--surface-hover);
  color: var(--ink);
}
.pv-icon-btn:focus-visible,
.pv-text-btn:focus-visible {
  outline: none;
  box-shadow: var(--focus-ring);
}
.pv-icon-btn:disabled {
  opacity: 0.45;
  cursor: default;
}
.pv-close {
  margin-left: 4px;
}
.preview-body {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  background: var(--bg);
}
.pv-state {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 10px;
  padding: 32px;
  text-align: center;
  color: var(--ink-secondary);
}
.pv-title {
  margin: 0;
  font-size: 15px;
  font-weight: 600;
  color: var(--ink);
}
.pv-msg {
  margin: 0;
  max-width: 560px;
  font-size: 13px;
  line-height: 1.7;
  color: var(--ink-secondary);
  overflow-wrap: anywhere;
}
.pv-actions {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: 8px;
  margin-top: 6px;
}
.pv-hint {
  flex: none;
  margin: 0;
  padding: 8px 14px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--muted);
  background: var(--surface);
  border-top: 1px solid var(--border-subtle);
}
.pv-banner {
  flex: none;
  padding: 7px 14px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--warning-ink);
  background: var(--warning-bg);
  border-bottom: 1px solid var(--border-subtle);
}
.spin {
  animation: pv-spin 0.9s linear infinite;
}
@keyframes pv-spin {
  to {
    transform: rotate(360deg);
  }
}
@media (prefers-reduced-motion: reduce) {
  .spin {
    animation: none;
  }
}
.image-wrap {
  flex: 1;
  min-height: 0;
  display: flex;
  overflow: auto;
  padding: 16px;
  background: var(--bg);
}
.image-wrap img {
  display: block;
  margin: auto;
  flex: none;
  user-select: none;
}
.audio-wrap {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 14px;
  padding: 24px;
  overflow: auto;
}
.audio-wrap audio {
  width: min(520px, 90%);
}
.audio-wrap .pv-hint {
  border-top: none;
  background: transparent;
  padding: 0;
  text-align: center;
}
.video-wrap {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  background: #0b1020;
}
.video-wrap video {
  flex: 1;
  min-height: 0;
  width: 100%;
  height: 100%;
  background: #000;
  object-fit: contain;
}
.video-wrap .pv-hint {
  background: rgba(15, 23, 42, 0.85);
  border-top: none;
  color: rgba(255, 255, 255, 0.82);
}
.pdf-wrap {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
}
.pdf-frame {
  flex: 1;
  min-height: 0;
  width: 100%;
  border: none;
  background: var(--surface);
}
.pdf-hint {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}
.text-wrap {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  background: var(--surface);
}
.text-pre {
  flex: 1;
  min-height: 0;
  margin: 0;
  padding: 14px 16px;
  overflow: auto;
  font-family: var(--font-mono);
  font-size: 12.5px;
  line-height: 1.65;
  color: var(--ink);
  white-space: pre;
  tab-size: 4;
  overflow-wrap: normal;
}
.text-pre:focus-visible {
  outline: none;
  box-shadow: inset var(--focus-ring);
}
@media (max-width: 720px) {
  .preview-overlay {
    padding: 8px;
  }
  .preview-meta {
    display: none;
  }
}
</style>
