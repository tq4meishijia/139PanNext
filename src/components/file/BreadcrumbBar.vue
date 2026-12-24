<script setup lang="ts">
import { computed, ref } from 'vue';
import {
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  ChevronRight,
  Copy,
  MoreHorizontal,
} from '@lucide/vue';
import { useFilesStore } from '../../stores/files';
import { useUiStore } from '../../stores/ui';
import { copyText } from '../../api/client';
import AnchoredMenu from '../common/AnchoredMenu.vue';

const files = useFilesStore();
const ui = useUiStore();
const moreBtnRef = ref<HTMLButtonElement | null>(null);
const moreOpen = ref(false);

const isShare = computed(() => files.isShareView.value);
const crumbs = computed(() => (isShare.value ? files.state.share.crumbs : files.state.crumbs));

const folded = computed(() => {
  if (crumbs.value.length <= 6) return { head: crumbs.value, hidden: [], tail: [] as typeof crumbs.value };
  return {
    head: crumbs.value.slice(0, 2),
    hidden: crumbs.value.slice(2, crumbs.value.length - 2),
    tail: crumbs.value.slice(-2),
  };
});

const displayPath = computed(() => (isShare.value ? crumbs.value.map((c) => c.name).join('/') : files.currentPath.value));

async function copyCurrentPath() {
  try {
    await copyText(displayPath.value);
    ui.pushToast({ type: 'success', message: '已复制路径' });
  } catch {
    ui.pushToast({ type: 'error', message: '复制路径失败，请手动选择复制' });
  }
}

function clickCrumb(origIndex: number) {
  if (isShare.value) void files.navigateShareCrumb(origIndex);
  else void files.openBreadcrumb(origIndex);
}

function origIndexOf(c: { name: string; path?: string; nodeId?: string }): number {
  const idx = crumbs.value.indexOf(c as never);
  return idx < 0 ? 0 : idx;
}
</script>

<template>
  <div class="breadcrumb-bar">
    <div class="nav-arrows">
      <button
        type="button"
        class="icon-btn icon-btn-sm"
        :disabled="!isShare && files.state.historyIndex <= 0"
        aria-label="后退"
        title="后退 (Alt+←)"
        @click="files.goBack()"
      >
        <ArrowLeft :size="16" :stroke-width="1.75" />
      </button>
      <button
        type="button"
        class="icon-btn icon-btn-sm"
        :disabled="!isShare && files.state.historyIndex >= files.state.history.length - 1"
        aria-label="前进"
        title="前进 (Alt+→)"
        @click="files.goForward()"
      >
        <ArrowRight :size="16" :stroke-width="1.75" />
      </button>
      <button
        type="button"
        class="icon-btn icon-btn-sm"
        :disabled="crumbs.length <= 1"
        aria-label="返回上级目录"
        title="返回上级 (Backspace)"
        @click="isShare ? (crumbs.length > 1 && files.navigateShareCrumb(crumbs.length - 2)) : files.goUp()"
      >
        <ArrowUp :size="16" :stroke-width="1.75" />
      </button>
    </div>

    <nav class="breadcrumb" data-testid="breadcrumb" aria-label="当前目录路径">
      <template v-for="(c, i) in folded.head" :key="`h-${origIndexOf(c)}`">
        <ChevronRight v-if="i > 0" :size="12" :stroke-width="1.75" class="sep-icon" />
        <span
          v-if="origIndexOf(c) === crumbs.length - 1"
          class="crumb-current"
          data-testid="breadcrumb-item"
          :data-path="isShare ? (c.nodeId || '') : (c.path || '')"
          aria-current="page"
        >{{ c.name }}</span>
        <button
          v-else
          type="button"
          class="crumb-btn"
          data-testid="breadcrumb-item"
          :data-path="isShare ? (c.nodeId || '') : (c.path || '')"
          @click="clickCrumb(origIndexOf(c))"
        >
          {{ c.name }}
        </button>
      </template>

      <template v-if="folded.hidden.length">
        <ChevronRight :size="12" :stroke-width="1.75" class="sep-icon" />
        <button
          ref="moreBtnRef"
          type="button"
          class="crumb-btn crumb-more"
          aria-label="展开被折叠的上级目录"
          title="上级目录"
          @click="moreOpen = !moreOpen"
        >
          <MoreHorizontal :size="16" :stroke-width="1.75" />
        </button>
        <AnchoredMenu :open="moreOpen" :anchor="moreBtnRef" :min-width="200" @close="moreOpen = false">
          <button
            v-for="h in folded.hidden"
            :key="`hid-${origIndexOf(h)}`"
            type="button"
            class="crumb-menu-item"
            @click="moreOpen = false; clickCrumb(origIndexOf(h))"
          >
            {{ h.name }}
          </button>
        </AnchoredMenu>
      </template>

      <template v-for="c in folded.tail" :key="`t-${origIndexOf(c)}`">
        <ChevronRight :size="12" :stroke-width="1.75" class="sep-icon" />
        <span
          v-if="origIndexOf(c) === crumbs.length - 1"
          class="crumb-current"
          data-testid="breadcrumb-item"
          :data-path="isShare ? (c.nodeId || '') : (c.path || '')"
          aria-current="page"
        >{{ c.name }}</span>
        <button
          v-else
          type="button"
          class="crumb-btn"
          data-testid="breadcrumb-item"
          :data-path="isShare ? (c.nodeId || '') : (c.path || '')"
          @click="clickCrumb(origIndexOf(c))"
        >
          {{ c.name }}
        </button>
      </template>
    </nav>

    <button
      type="button"
      class="icon-btn icon-btn-sm"
      data-testid="breadcrumb-copy-btn"
      aria-label="复制当前路径"
      title="复制当前路径"
      @click="copyCurrentPath"
    >
      <Copy :size="16" :stroke-width="1.75" />
    </button>
  </div>
</template>

<style scoped>
.breadcrumb-bar {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  flex: 1;
  min-width: 0;
}
.nav-arrows {
  display: flex;
  align-items: center;
  gap: 2px;
}
.breadcrumb {
  flex: 1;
  min-width: 0;
  height: 32px;
  display: flex;
  align-items: center;
  padding: 0 var(--space-2);
  background: var(--surface);
  border-radius: var(--radius-md);
  overflow-x: auto;
  white-space: nowrap;
  scrollbar-width: none;
}
.breadcrumb::-webkit-scrollbar {
  display: none;
}
.crumb-btn {
  padding: 2px var(--space-2);
  border-radius: var(--radius-sm);
  font-size: var(--text-sm);
  color: var(--ink-secondary);
  flex-shrink: 0;
}
.crumb-btn:hover {
  background: var(--surface-hover);
  color: var(--accent-ink);
}
.crumb-more {
  display: inline-flex;
  align-items: center;
}
.crumb-current {
  padding: 2px var(--space-2);
  font-size: var(--text-sm);
  color: var(--ink);
  font-weight: 500;
  overflow: hidden;
  text-overflow: ellipsis;
  max-width: 280px;
  display: inline-block;
  vertical-align: middle;
}
.sep-icon {
  color: var(--muted);
  flex-shrink: 0;
}
.crumb-menu-item {
  display: block;
  width: 100%;
  text-align: left;
  padding: var(--space-2) var(--space-3);
  font-size: var(--text-sm);
  color: var(--ink);
  border-radius: var(--radius-sm);
}
.crumb-menu-item:hover {
  background: var(--surface-hover);
}
</style>
