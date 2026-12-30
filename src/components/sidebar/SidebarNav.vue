<script setup lang="ts">
import { computed } from 'vue';
import {
  ArrowDownToLine,
  ArrowUpFromLine,
  HardDrive,
  Link2,
  PanelLeft,
  Trash2,
  Share2,
} from '@lucide/vue';
import { useUiStore } from '../../stores/ui';
import { useFilesStore } from '../../stores/files';
import { useDownloadStore } from '../../stores/downloads';
import { useTransferStore } from '../../stores/transfers';
import { useAuthStore } from '../../stores/auth';
import DirectoryTree from './DirectoryTree.vue';
import QuotaCard from './QuotaCard.vue';

const ui = useUiStore();
const files = useFilesStore();
const downloads = useDownloadStore();
const transfers = useTransferStore();
const auth = useAuthStore();

const collapsed = computed(() => ui.state.sidebarCollapsed);

const capacityTitle = computed(() => {
  const q = auth.quota.value;
  if (!q) return '云盘容量（点击展开侧栏查看）';
  return `容量：已用 ${Math.round((q.used / Math.max(1, q.total)) * 100)}%，剩余 ${Math.round((q.free / (1024 ** 3)) * 10) / 10} GB`;
});

function goFiles() {
  if (files.state.domain === 'share') {
    void files.setDomain('personal_new');
  } else {
    ui.setSection('files');
  }
}

function goShares() {
  if (files.state.domain !== 'share') void files.setDomain('share');
  else ui.setSection('shares');
}
</script>

<template>
  <aside
    class="sidebar"
    :class="{ 'sidebar-collapsed': collapsed }"
    data-testid="sidebar"
    :style="{ width: collapsed ? 'var(--sidebar-collapsed-w)' : 'var(--sidebar-w)' }"
  >
    <nav class="nav-group" aria-label="主导航">
      <button
        type="button"
        class="nav-item"
        :class="{ active: ui.state.activeSection === 'files' && !files.isShareView.value }"
        data-testid="nav-files"
        :title="collapsed ? '我的文件' : undefined"
        @click="goFiles"
      >
        <HardDrive :size="16" :stroke-width="1.75" class="nav-icon" />
        <span v-if="!collapsed" class="nav-text">我的文件</span>
      </button>

      <button
        type="button"
        class="nav-item"
        :class="{ active: ui.state.activeSection === 'downloads' }"
        data-testid="nav-downloads"
        :title="collapsed ? '下载管理' : undefined"
        @click="ui.setSection('downloads')"
      >
        <ArrowDownToLine :size="16" :stroke-width="1.75" class="nav-icon" />
        <span v-if="!collapsed" class="nav-text">下载管理</span>
        <span v-if="!collapsed && downloads.activeCount.value > 0" class="badge-pill">{{ downloads.activeCount.value }}</span>
        <span v-else-if="collapsed && downloads.activeCount.value > 0" class="collapsed-dot" />
      </button>

      <button
        type="button"
        class="nav-item"
        :class="{ active: ui.state.activeSection === 'uploads' }"
        data-testid="nav-uploads"
        :title="collapsed ? '上传任务' : undefined"
        @click="ui.setSection('uploads')"
      >
        <ArrowUpFromLine :size="16" :stroke-width="1.75" class="nav-icon" />
        <span v-if="!collapsed" class="nav-text">上传任务</span>
        <span v-if="!collapsed && transfers.activeUploads.value > 0" class="badge-pill">{{ transfers.activeUploads.value }}</span>
        <span v-else-if="collapsed && transfers.activeUploads.value > 0" class="collapsed-dot" />
      </button>

      <button
        type="button"
        class="nav-item"
        :class="{ active: files.isShareView.value || ui.state.activeSection === 'shares' }"
        data-testid="nav-shares"
        :title="collapsed ? '分享链接' : undefined"
        @click="goShares"
      >
        <Link2 :size="16" :stroke-width="1.75" class="nav-icon" />
        <span v-if="!collapsed" class="nav-text">分享链接</span>
      </button>

      <button
        type="button"
        class="nav-item"
        :class="{ active: ui.state.activeSection === 'recycle' }"
        data-testid="nav-recycle"
        :title="collapsed ? '回收站' : undefined"
        @click="ui.setSection('recycle')"
      >
        <Trash2 :size="16" :stroke-width="1.75" class="nav-icon" />
        <span v-if="!collapsed" class="nav-text">回收站</span>
      </button>

      <button
        type="button"
        class="nav-item"
        :class="{ active: ui.state.activeSection === 'share-manage' }"
        data-testid="nav-share-manage"
        :title="collapsed ? '我的分享' : undefined"
        @click="ui.setSection('share-manage')"
      >
        <Share2 :size="16" :stroke-width="1.75" class="nav-icon" />
        <span v-if="!collapsed" class="nav-text">我的分享</span>
      </button>
    </nav>

    <div v-if="!collapsed" class="tree-section">
      <div class="tree-heading">目录</div>
      <div class="tree-scroll">
        <DirectoryTree v-if="files.state.domain !== 'share' && auth.loggedIn.value" />
        <div v-else-if="files.state.domain === 'share'" class="tree-hint muted-text">分享模式使用上方面包屑浏览目录</div>
        <div v-else class="tree-hint muted-text">登录后可浏览云盘目录树</div>
      </div>
    </div>

    <div v-else class="collapsed-bottom">
      <button
        type="button"
        class="icon-btn"
        title="展开侧边栏 (Ctrl+B)"
        aria-label="展开侧边栏"
        @click="ui.toggleSidebar()"
      >
        <PanelLeft :size="20" :stroke-width="1.75" />
      </button>
      <button
        type="button"
        class="icon-btn"
        :title="capacityTitle"
        aria-label="容量信息"
        @click="ui.toggleSidebar()"
      >
        <HardDrive :size="20" :stroke-width="1.75" />
      </button>
    </div>

    <QuotaCard v-if="!collapsed" />
  </aside>
</template>

<style scoped>
.sidebar {
  background: var(--surface-sidebar, var(--bg));
  border-right: 1px solid var(--border-subtle);
  display: flex;
  flex-direction: column;
  flex-shrink: 0;
  min-height: 0;
  transition: width var(--dur-base) var(--ease-out);
  overflow: hidden;
}
.nav-group {
  padding: 10px 8px var(--space-2);
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.nav-item {
  position: relative;
  height: 36px;
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 0 10px;
  border-radius: var(--radius-sm);
  color: var(--ink);
  font-size: var(--text-sm);
  text-align: left;
  white-space: nowrap;
  transition: background-color var(--dur-fast) var(--ease-out);
}
.nav-item:hover {
  background: var(--surface-hover);
}
.nav-item.active {
  background: var(--surface);
  color: var(--ink);
  font-weight: 500;
  box-shadow: var(--shadow-card);
}
.nav-item.active::before {
  content: '';
  position: absolute;
  left: 0;
  top: 10px;
  bottom: 10px;
  width: 3px;
  border-radius: var(--radius-full);
  background: var(--accent);
}
.nav-item.active .nav-icon {
  color: var(--accent-ink);
}
.nav-icon {
  flex-shrink: 0;
}
.nav-text {
  flex: 1;
  overflow: hidden;
  text-overflow: ellipsis;
}
.collapsed-dot {
  position: absolute;
  top: 6px;
  right: 6px;
  width: 6px;
  height: 6px;
  border-radius: var(--radius-full);
  background: var(--accent);
}
.sidebar-collapsed .nav-item {
  width: 40px;
  padding: 0;
  justify-content: center;
  margin: 0 auto;
}
.tree-section {
  flex: 1;
  min-height: 120px;
  display: flex;
  flex-direction: column;
  border-top: 1px solid var(--border-subtle);
  margin-top: var(--space-1);
  overflow: hidden;
}
.tree-heading {
  padding: var(--space-2) var(--space-3) var(--space-1);
  font-size: var(--text-xs);
  color: var(--muted);
}
.tree-scroll {
  flex: 1;
  overflow-y: auto;
}
.tree-hint {
  padding: var(--space-2) var(--space-3);
}
.collapsed-bottom {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: flex-end;
  gap: var(--space-2);
  padding-bottom: var(--space-3);
}
</style>
