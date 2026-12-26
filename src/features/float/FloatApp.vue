<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted } from 'vue';
import {
  AppWindow,
  ArrowDownToLine,
  ArrowUpToLine,
  GripVertical,
  LoaderCircle,
  LogIn,
  Pause,
  Play,
  Settings,
  X,
} from '@lucide/vue';
import { createFloatController } from './floatController';
import type { FloatSummary } from './floatSummary';
import { floatDeps } from './floatApi';
import { useUiStore } from '../../stores/ui';
import './float.css';

const controller = createFloatController(floatDeps);
const state = controller.state;

const summary = computed<FloatSummary>(() => state.summary);
const showSkeleton = computed(() => state.loading && !state.loaded);
const showErrorState = computed(() => !state.loaded && !state.loading && state.error !== null);
const showLoggedOut = computed(() => state.loaded && !summary.value.loggedIn);
const showEmpty = computed(() => state.loaded && summary.value.loggedIn && summary.value.isEmpty);
const showMeters = computed(() => state.loaded && summary.value.loggedIn && !summary.value.isEmpty);

const headerStateText = computed(() => {
  if (!state.loaded) return state.loading ? '同步中' : '';
  if (!summary.value.loggedIn) return '未登录';
  if (summary.value.isEmpty) return '空闲';
  return summary.value.engineWarning ? '下载引擎离线' : '传输中';
});

const controlsLocked = computed(() => state.busy !== null || state.opening !== null);
const pauseDisabled = computed(
  () => controlsLocked.value || !state.loaded || !summary.value.canPauseAll,
);
const resumeDisabled = computed(
  () => controlsLocked.value || !state.loaded || !summary.value.canResumeAll,
);
const pauseLabel = computed(() => (state.busy === 'pause' ? '暂停中…' : '暂停全部'));
const resumeLabel = computed(() => (state.busy === 'resume' ? '继续中…' : '继续全部'));

function onHeaderMouseDown(event: MouseEvent): void {
  if (event.button !== 0) return;
  const target = event.target as HTMLElement | null;
  if (target && target.closest('button')) return;
  void controller.startDrag();
}

function openMain(section: 'main' | 'settings'): void {
  void controller.openMain(section);
}

function pauseAll(): void {
  void controller.pauseAll();
}

function resumeAll(): void {
  void controller.resumeAll();
}

function closeWidget(): void {
  void controller.closeWidget();
}

function retry(): void {
  void controller.retry();
}

function dismissError(): void {
  controller.dismissError();
}

function onDragHandleMouseDown(event: MouseEvent): void {
  if (event.button !== 0) return;
  event.preventDefault();
  void controller.startDrag();
}

onMounted(() => {
  // 与主窗口共用同一套主题（含跟随系统），令牌来自 tokens.css。
  useUiStore().initTheme();
  void controller.init();
});

onBeforeUnmount(() => {
  controller.dispose();
});
</script>

<template>
  <div class="float-root" :class="{ 'is-disconnected': !summary.loggedIn && state.loaded }">
    <header class="float-header" @mousedown="onHeaderMouseDown">
      <div class="float-brand">
        <span class="float-mark" aria-hidden="true">
          <ArrowUpToLine :size="13" :stroke-width="2.4" />
        </span>
        <span class="float-title">139PanNext</span>
        <span
          class="float-chip"
          :class="{
            'is-live': showMeters && !summary.engineWarning,
            'is-warn': showMeters && !!summary.engineWarning,
          }"
        >
          {{ headerStateText }}
        </span>
      </div>
      <div class="float-window-actions">
        <button
          type="button"
          class="float-icon-btn"
          title="打开主窗口"
          aria-label="打开主窗口"
          :disabled="controlsLocked"
          @click="openMain('main')"
        >
          <LoaderCircle v-if="state.opening === 'main'" :size="14" class="spin" />
          <AppWindow v-else :size="14" />
        </button>
        <button
          type="button"
          class="float-icon-btn"
          title="打开设置"
          aria-label="打开设置"
          :disabled="controlsLocked"
          @click="openMain('settings')"
        >
          <LoaderCircle v-if="state.opening === 'settings'" :size="14" class="spin" />
          <Settings v-else :size="14" />
        </button>
        <button
          type="button"
          class="float-icon-btn float-icon-btn--close"
          title="关闭悬浮窗（可在主窗口设置中重新开启）"
          aria-label="关闭悬浮窗"
          :disabled="controlsLocked"
          @click="closeWidget"
        >
          <X :size="14" />
        </button>
      </div>
    </header>

    <main class="float-body" aria-live="polite">
      <!-- 首次加载：骨架屏 -->
      <div v-if="showSkeleton" class="float-skeleton" aria-hidden="true">
        <div class="float-skeleton-row">
          <span class="sk sk-dot"></span>
          <span class="sk sk-line sk-line--wide"></span>
          <span class="sk sk-line sk-line--short"></span>
        </div>
        <div class="float-skeleton-row">
          <span class="sk sk-dot"></span>
          <span class="sk sk-line sk-line--mid"></span>
          <span class="sk sk-line sk-line--short"></span>
        </div>
      </div>

      <!-- 首次加载失败且没有任何快照：错误态 + 重试 -->
      <div v-else-if="showErrorState" class="float-empty float-empty--error" role="alert">
        <span class="float-empty-icon"><X :size="16" /></span>
        <p class="float-empty-title">暂时无法读取传输状态</p>
        <p class="float-empty-desc">{{ state.error }}</p>
        <button type="button" class="float-btn float-btn--primary float-btn--compact" :disabled="state.loading" @click="retry">
          重新加载
        </button>
      </div>

      <!-- 登录失效：友好提示，不展示过期任务 -->
      <div v-else-if="showLoggedOut" class="float-empty">
        <span class="float-empty-icon"><LogIn :size="16" /></span>
        <p class="float-empty-title">登录已失效</p>
        <p class="float-empty-desc">请打开主窗口重新登录后查看传输进度</p>
        <button
          type="button"
          class="float-btn float-btn--primary float-btn--compact"
          :disabled="controlsLocked"
          @click="openMain('main')"
        >
          <LoaderCircle v-if="state.opening === 'main'" :size="13" class="spin" />
          打开主窗口
        </button>
      </div>

      <!-- 空闲 -->
      <div v-else-if="showEmpty" class="float-empty">
        <span class="float-empty-icon float-empty-icon--ok"><ArrowUpToLine :size="16" /></span>
        <p class="float-empty-title">暂无传输任务</p>
        <p class="float-empty-desc">在主窗口开始上传或下载后，这里会显示进度</p>
      </div>

      <!-- 核心摘要：上传 / 下载 -->
      <template v-else-if="showMeters">
        <section class="float-meter" :class="`is-${summary.uploads.tone}`" aria-label="上传进度">
          <div class="float-meter-head">
            <span class="float-meter-icon float-meter-icon--upload" aria-hidden="true">
              <ArrowUpToLine :size="13" />
            </span>
            <span class="float-meter-name">上传</span>
            <span class="float-meter-count">{{ summary.uploads.countLabel }}</span>
            <span class="float-meter-speed" :title="`上传速度 ${summary.uploads.speedLabel}`">
              {{ summary.uploads.speedLabel }}
            </span>
          </div>
          <div class="float-meter-track">
            <div
              class="float-meter-fill"
              :class="{ 'is-indeterminate': summary.uploads.indeterminate }"
              :style="{ width: summary.uploads.indeterminate ? '35%' : `${summary.uploads.percent ?? 0}%` }"
            ></div>
          </div>
          <div class="float-meter-foot">
            <span>{{ summary.uploads.indeterminate ? '等待上传进度' : '总进度' }}</span>
            <span class="float-meter-percent">{{ summary.uploads.percentLabel }}</span>
          </div>
        </section>

        <section class="float-meter" :class="`is-${summary.downloads.tone}`" aria-label="下载进度">
          <div class="float-meter-head">
            <span class="float-meter-icon float-meter-icon--download" aria-hidden="true">
              <ArrowDownToLine :size="13" />
            </span>
            <span class="float-meter-name">下载</span>
            <span class="float-meter-count">{{ summary.downloads.countLabel }}</span>
            <span
              class="float-meter-speed"
              :class="{ 'is-warn': !!summary.engineWarning }"
              :title="summary.engineWarning || `下载速度 ${summary.downloads.speedLabel}`"
            >
              {{ summary.engineWarning ? '引擎未连接' : summary.downloads.speedLabel }}
            </span>
          </div>
          <div class="float-meter-track">
            <div
              class="float-meter-fill"
              :class="{ 'is-indeterminate': summary.downloads.indeterminate }"
              :style="{ width: summary.downloads.indeterminate ? '35%' : `${summary.downloads.percent ?? 0}%` }"
            ></div>
          </div>
          <div class="float-meter-foot">
            <span>{{ summary.downloads.indeterminate ? '等待下载进度' : '总进度' }}</span>
            <span class="float-meter-percent">{{ summary.downloads.percentLabel }}</span>
          </div>
        </section>
      </template>
    </main>

    <footer class="float-footer">
      <button
        type="button"
        class="float-btn float-btn--primary"
        :disabled="pauseDisabled"
        :aria-busy="state.busy === 'pause'"
        title="暂停全部上传与下载任务"
        @click="pauseAll"
      >
        <LoaderCircle v-if="state.busy === 'pause'" :size="13" class="spin" />
        <Pause v-else :size="13" :stroke-width="2.4" />
        {{ pauseLabel }}
      </button>
      <button
        type="button"
        class="float-btn"
        :disabled="resumeDisabled"
        :aria-busy="state.busy === 'resume'"
        title="继续全部已暂停的上传与下载任务"
        @click="resumeAll"
      >
        <LoaderCircle v-if="state.busy === 'resume'" :size="13" class="spin" />
        <Play v-else :size="13" :stroke-width="2.4" />
        {{ resumeLabel }}
      </button>
      <span class="float-drag-hint" title="按住拖动悬浮窗" aria-hidden="true" @mousedown="onDragHandleMouseDown">
        <GripVertical :size="14" />
      </span>
    </footer>

    <!-- 操作/刷新错误提示（已有快照时以浮层展示，不挤压布局） -->
    <Transition name="float-toast">
      <div v-if="state.error && state.loaded" class="float-toast" role="alert">
        <span class="float-toast-text">{{ state.error }}</span>
        <button type="button" class="float-toast-close" aria-label="关闭提示" @click="dismissError">
          <X :size="12" />
        </button>
      </div>
    </Transition>
  </div>
</template>
