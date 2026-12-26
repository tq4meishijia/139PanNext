<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import type { FileItem } from '../../types/api';
import FileTypeIcon from './FileTypeIcon.vue';
import {
  createThumbnailView,
  isEligibleThumbnail,
  thumbnailLoader,
  type ThumbnailTarget,
} from '../../utils/thumbnailLoader';

const props = withDefaults(
  defineProps<{
    item: FileItem;
    /** 降级文件类型图标的尺寸（行 16 / 网格 40） */
    size?: number;
    variant?: 'row' | 'grid';
  }>(),
  { size: 16, variant: 'row' },
);

const view = createThumbnailView(thumbnailLoader);
const state = view.state;
const rootEl = ref<HTMLElement | null>(null);
const imgFailed = ref(false);

let observer: IntersectionObserver | null = null;
let visible = false;
let unmounted = false;

const target = (): ThumbnailTarget => ({
  id: props.item.id,
  updated: props.item.updated,
  thumb: props.item.thumb,
  isDir: props.item.isDir,
});

const showImage = computed(
  () => state.value.status === 'loaded' && !!state.value.dataUrl && !imgFailed.value,
);

const effectiveStatus = computed(() => {
  if (state.value.status === 'loaded' && (imgFailed.value || !state.value.dataUrl)) return 'fallback';
  return state.value.status;
});

function disconnect(): void {
  if (observer) {
    observer.disconnect();
    observer = null;
  }
}

function startLoad(): void {
  if (unmounted) return;
  const t = target();
  if (!isEligibleThumbnail(t)) {
    view.reset();
    return;
  }
  imgFailed.value = false;
  void view.load(t);
}

function observe(): void {
  disconnect();
  visible = false;
  imgFailed.value = false;
  // 条目更新（updatedAt/URL 变化）或切换列表：旧请求的结果全部失效
  view.reset();
  const t = target();
  if (!isEligibleThumbnail(t)) return;
  const el = rootEl.value;
  if (typeof IntersectionObserver !== 'undefined' && el) {
    // 仅当条目进入可视区（前后各留 200px 缓冲）时才触发加载
    observer = new IntersectionObserver(
      (entries) => {
        if (visible) return;
        if (entries.some((entry) => entry.isIntersecting)) {
          visible = true;
          startLoad();
          disconnect();
        }
      },
      { rootMargin: '200px 0px', threshold: 0.01 },
    );
    observer.observe(el);
  } else {
    // 无 IntersectionObserver 的环境：直接加载（失败会降级为类型图标）
    visible = true;
    startLoad();
  }
}

onMounted(observe);

// 文件更新/重命名/同位置复用组件时，重新按新的 key 加载
watch(
  () => [props.item.id, props.item.updated, props.item.thumb, props.item.isDir] as const,
  () => observe(),
);

onBeforeUnmount(() => {
  unmounted = true;
  disconnect();
  view.reset();
});
</script>

<template>
  <span
    ref="rootEl"
    class="file-thumb"
    :class="[`file-thumb-${variant}`, { 'file-thumb-loaded': showImage }]"
    :data-thumb-status="effectiveStatus"
    aria-hidden="true"
  >
    <img
      v-if="showImage"
      class="file-thumb-img"
      data-testid="file-thumb-img"
      :src="state.dataUrl"
      :alt="item.name"
      draggable="false"
      decoding="async"
      @error="imgFailed = true"
    />
    <FileTypeIcon v-else :name="item.name" :is-dir="item.isDir" :size="size" />
  </span>
</template>

<style scoped>
.file-thumb {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: none;
  overflow: hidden;
  line-height: 0;
}
.file-thumb-row {
  width: 16px;
  height: 16px;
  border-radius: 2px;
}
.file-thumb-grid {
  width: 100%;
  height: 100%;
}
.file-thumb-img {
  display: block;
  width: 100%;
  height: 100%;
  object-fit: cover;
  background: var(--surface-inset);
  animation: file-thumb-fade-in 160ms ease-out;
}
@keyframes file-thumb-fade-in {
  from {
    opacity: 0;
  }
  to {
    opacity: 1;
  }
}
@media (prefers-reduced-motion: reduce) {
  .file-thumb-img {
    animation: none;
  }
}
</style>
