<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import { getCurrentWindow } from '@tauri-apps/api/window';
import type { UnlistenFn } from '@tauri-apps/api/event';
import type { FileItem, NativeDropPayload } from './types/api';
import { useUiStore } from './stores/ui';
import { useAuthStore } from './stores/auth';
import { useFilesStore } from './stores/files';
import { useRecycleStore } from './stores/recycle';
import { useDownloadStore } from './stores/downloads';
import { useTransferStore } from './stores/transfers';
import { useSettingsStore } from './stores/settings';
import { useSearchStore } from './stores/search';
import { usePreviewStore } from './stores/preview';
import { useShareManageStore } from './stores/shareManage';
import { useUpdaterStore } from './stores/updater';
import { registerAccountViewSync } from './utils/accountScoped';
import { listenSafe, pickUploadFiles } from './api/client';
import { floatWidgetMain } from './features/float/useFloatWidgetMain';

import TopToolbar from './components/topbar/TopToolbar.vue';
import SidebarNav from './components/sidebar/SidebarNav.vue';
import StatusBar from './components/StatusBar.vue';
import FilesView from './views/FilesView.vue';
import RecycleBinView from './views/RecycleBinView.vue';
import DownloadManagerView from './components/download/DownloadManagerView.vue';
import UploadTasksView from './components/upload/UploadTasksView.vue';
import ShareManageView from './components/share/ShareManageView.vue';
import CreateShareDialog from './components/share/CreateShareDialog.vue';
import RevokeShareDialog from './components/share/RevokeShareDialog.vue';
import TransferDrawer from './components/transfer/TransferDrawer.vue';
import LoginDialog from './components/auth/LoginDialog.vue';
import TransferSettingsDialog from './components/settings/TransferSettingsDialog.vue';
import MkdirDialog from './components/modals/MkdirDialog.vue';
import MoveCopyDialog from './components/modals/MoveCopyDialog.vue';
import DeleteConfirmDialog from './components/modals/DeleteConfirmDialog.vue';
import DirectLinkDialog from './components/modals/DirectLinkDialog.vue';
import DownloadConfirmDialog from './components/modals/DownloadConfirmDialog.vue';
import ContextMenu from './components/file/ContextMenu.vue';
import ToastHost from './components/common/ToastHost.vue';
import DropUploadOverlay from './components/common/DropUploadOverlay.vue';
import FilePreviewViewer from './components/preview/FilePreviewViewer.vue';
import TabBar from './features/tabs/TabBar.vue';
import { useTabsStore } from './features/tabs/tabStore';
import CrossWindowDragLayer from './features/crossWindow/CrossWindowDragLayer.vue';
import UpdaterDialog from './components/modals/UpdaterDialog.vue';

const ui = useUiStore();
const auth = useAuthStore();
const files = useFilesStore();
const recycle = useRecycleStore();
const downloads = useDownloadStore();
const transfers = useTransferStore();
const settings = useSettingsStore();
const search = useSearchStore();
const preview = usePreviewStore();
const share = useShareManageStore();
const tabs = useTabsStore();

// F20：每个窗口启动时把当前工作区作为第一个标签；不持久化（刷新/重启回到单标签）。
tabs.initTabs();
const updater = useUpdaterStore();

const dragActive = ref(false);
const mkdirBusy = ref(false);
const deleteBusy = ref(false);

let unlistenNativeDrop: UnlistenFn | null = null;
let unlistenDrag: UnlistenFn | null = null;
let lastDropKey = '';
let lastDropAt = 0;

const currentSection = computed(() => ui.state.activeSection);
const mkdirExisting = computed(() => files.state.items.filter((i) => i.isDir).map((i) => i.name));
const moveTargets = computed(() => files.selectedItems.value);
const deleteTargets = computed(() =>
  files.state.deleteItems.length ? files.state.deleteItems : files.selectedItems.value,
);
const downloadTargets = computed(() => files.state.downloadConfirmItems);

async function handleDropPaths(paths: string[]) {
  if (!paths || !paths.length) return;
  const key = paths.join('|');
  const now = Date.now();
  if (key === lastDropKey && now - lastDropAt < 1500) return;
  lastDropKey = key;
  lastDropAt = now;
  if (!files.canWrite.value) {
    ui.pushToast({ type: 'info', message: '当前存储域仅支持浏览与下载（或请先登录个人云新版）' });
    return;
  }
  const ok = await transfers.enqueueUpload(paths, files.currentPath.value);
  if (ok) ui.pushToast({ type: 'info', message: '已上传到当前目录，进度可在底部传输栏查看' });
}

async function onMkdirConfirm(name: string) {
  mkdirBusy.value = true;
  await files.mkdir(name);
  mkdirBusy.value = false;
}

async function onMoveCopyConfirm(target: string) {
  const mode = files.state.moveCopyMode;
  if (!mode) return;
  const ok = await files.moveCopy(moveTargets.value, target, mode === 'copy');
  if (ok) files.state.moveCopyMode = null;
}

async function onDeleteConfirm() {
  if (deleteBusy.value) return;
  deleteBusy.value = true;
  await files.removeSelected();
  deleteBusy.value = false;
}

async function onDownloadConfirm(dir: string) {
  const items: FileItem[] = downloadTargets.value;
  files.state.downloadConfirmOpen = false;
  await files.downloadFiles(items, dir, true);
}

function anyModalOpen(): boolean {
  return Boolean(
    auth.state.loginDialogOpen ||
      settings.state.dialogOpen ||
      files.state.mkdirOpen ||
      files.state.moveCopyMode ||
      files.state.deleteOpen ||
      files.state.downloadConfirmOpen ||
      files.state.directLink.open ||
      preview.state.open ||
      recycle.state.confirmDelete ||
      recycle.state.confirmClear ||
      share.state.create.open ||
      share.state.revoke.open ||
      updater.state.dialogOpen,
  );
}

async function triggerQuickUpload() {
  if (!files.canWrite.value) {
    ui.pushToast({ type: 'info', message: '上传目前仅支持个人云新版（请先登录）' });
    return;
  }
  try {
    const paths = await pickUploadFiles();
    if (paths.length) await files.enqueueUploadPaths(paths);
  } catch {
    // user cancelled or dialog unavailable
  }
}

function onGlobalKeydown(e: KeyboardEvent) {
  const target = e.target as HTMLElement | null;
  const inInput = target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable);
  const key = e.key;

  // F20 多标签快捷键：Ctrl+T 新建、Ctrl+W 关闭当前（仅当多于一个）、Ctrl+Tab 循环、Ctrl+1..9 直达。
  if ((e.ctrlKey || e.metaKey) && !e.altKey) {
    if (key === 't' || key === 'T') {
      e.preventDefault();
      void tabs.createTab();
      return;
    }
    if (key === 'w' || key === 'W') {
      e.preventDefault();
      if (tabs.state.tabs.length > 1) void tabs.closeTab(tabs.state.activeId);
      return;
    }
    if (key === 'Tab') {
      e.preventDefault();
      void tabs.cycleTab(e.shiftKey ? -1 : 1);
      return;
    }
    if (!e.shiftKey && /^[1-9]$/.test(key)) {
      if (tabs.state.tabs.length > 1) {
        e.preventDefault();
        void tabs.activateTabIndex(Number(key) - 1);
      }
      return;
    }
  }

  if ((e.ctrlKey || e.metaKey) && (key === 'f' || key === 'F')) {
    e.preventDefault();
    document.querySelector<HTMLInputElement>('[data-testid="search-input"]')?.focus();
    return;
  }
  if ((e.ctrlKey || e.metaKey) && (key === 'b' || key === 'B')) {
    e.preventDefault();
    ui.toggleSidebar();
    return;
  }
  if ((e.ctrlKey || e.metaKey) && (key === 'j' || key === 'J')) {
    e.preventDefault();
    transfers.toggleDrawer();
    return;
  }
  if (key === 'F5' || ((e.ctrlKey || e.metaKey) && (key === 'r' || key === 'R'))) {
    e.preventDefault();
    if (currentSection.value === 'recycle') void recycle.refresh();
    else if (currentSection.value === 'share-manage') void share.refresh();
    else void files.refresh();
    return;
  }
  if ((e.ctrlKey || e.metaKey) && (key === 'n' || key === 'N')) {
    e.preventDefault();
    files.openMkdir();
    return;
  }
  if ((e.ctrlKey || e.metaKey) && (key === 'u' || key === 'U')) {
    e.preventDefault();
    void triggerQuickUpload();
    return;
  }
  if (e.altKey && key === 'ArrowLeft') {
    e.preventDefault();
    void files.goBack();
    return;
  }
  if (e.altKey && key === 'ArrowRight') {
    e.preventDefault();
    void files.goForward();
    return;
  }
  if (key === 'Escape') {
    if (files.state.renamingId) files.state.renamingId = null;
    else if (!anyModalOpen() && search.state.active) {
      // F05：Esc 关闭全盘搜索面板并回到原目录视图（目录导航/排序/过滤状态不变）。
      search.close();
      files.state.searchQuery = '';
    } else if (files.state.selectedIds.length && !anyModalOpen()) files.clearSelection();
    return;
  }
  if (key === 'Backspace' && !inInput && !anyModalOpen() && (currentSection.value === 'files' || currentSection.value === 'shares')) {
    if (search.state.active) return; // 搜索面板打开时 Backspace 不触发目录返回，避免面板背后的目录被导航
    e.preventDefault();
    if (files.isShareView.value) {
      if (files.state.share.crumbs.length > 1) void files.navigateShareCrumb(files.state.share.crumbs.length - 2);
    } else {
      void files.goUp();
    }
  }
}

onMounted(async () => {
  ui.initTheme();
  window.addEventListener('keydown', onGlobalKeydown);
  registerAccountViewSync();

  void auth.fetchStatus().then(() => {
    if (auth.loggedIn.value) void files.refresh();
  });
  void auth.initLoginEvents();
  void downloads.init();
  void transfers.init();
  void settings.load();
  // F18：启动主窗口侧的悬浮窗状态同步 + 监听悬浮窗的「打开主窗口/设置」通知；不主动创建悬浮窗。
  void floatWidgetMain.init();

  unlistenNativeDrop = await listenSafe<NativeDropPayload>('native-drop', (payload) => {
    if (payload?.paths?.length) void handleDropPaths(payload.paths);
  });

  try {
    unlistenDrag = await getCurrentWindow().onDragDropEvent((event) => {
      const p = event.payload;
      if (p.type === 'enter' || p.type === 'over') dragActive.value = true;
      else if (p.type === 'leave') dragActive.value = false;
      else if (p.type === 'drop') {
        dragActive.value = false;
        void handleDropPaths(p.paths);
      }
    });
  } catch {
    // Not running inside a Tauri window (browser preview)
  }
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onGlobalKeydown);
  unlistenNativeDrop?.();
  unlistenDrag?.();
  downloads.dispose();
  transfers.dispose();
  auth.disposeListeners();
  floatWidgetMain.dispose();
});
</script>

<template>
  <div class="app-shell" @click="ui.closeContextMenu()">
    <TabBar />
    <TopToolbar />
    <div class="app-middle">
      <SidebarNav />
      <main class="main-workspace">
        <DownloadManagerView v-if="currentSection === 'downloads'" />
        <UploadTasksView v-else-if="currentSection === 'uploads'" />
        <RecycleBinView v-else-if="currentSection === 'recycle'" />
        <ShareManageView v-else-if="currentSection === 'share-manage'" />
        <FilesView v-else />
        <TransferDrawer />
      </main>
    </div>
    <StatusBar />

    <LoginDialog />
    <TransferSettingsDialog :open="settings.state.dialogOpen" @close="settings.closeDialog()" />
    <UpdaterDialog />
    <MkdirDialog
      :open="files.state.mkdirOpen"
      :current-path="files.currentPath.value"
      :existing-names="mkdirExisting"
      :busy="mkdirBusy"
      @close="files.state.mkdirOpen = false"
      @confirm="onMkdirConfirm"
    />
    <MoveCopyDialog
      :open="!!files.state.moveCopyMode"
      :mode="files.state.moveCopyMode || 'move'"
      :sources="moveTargets"
      :current-domain="files.state.domain"
      :current-path="files.currentPath.value"
      @close="files.state.moveCopyMode = null"
      @confirm="onMoveCopyConfirm"
    />
    <DeleteConfirmDialog
      :open="files.state.deleteOpen"
      :items="deleteTargets"
      :busy="deleteBusy"
      @close="files.state.deleteOpen = false"
      @confirm="onDeleteConfirm"
    />
    <DirectLinkDialog
      :open="files.state.directLink.open"
      :file-name="files.state.directLink.fileName"
      :url="files.state.directLink.url"
      :error="files.state.directLink.error"
      @close="files.state.directLink.open = false"
    />
    <DownloadConfirmDialog
      :open="files.state.downloadConfirmOpen"
      :files="downloadTargets"
      :default-dir="settings.state.settings.defaultDownloadDir"
      @close="files.state.downloadConfirmOpen = false"
      @confirm="onDownloadConfirm"
    />
    <CreateShareDialog />
    <RevokeShareDialog />

    <ContextMenu />
    <FilePreviewViewer />
    <ToastHost />
    <CrossWindowDragLayer />
    <DropUploadOverlay
      :active="dragActive"
      :target-path="files.currentPath.value"
      :disabled="!files.canWrite.value"
      disabled-reason="当前存储域仅支持浏览与下载（或请先登录个人云新版）"
    />
  </div>
</template>

<style scoped>
.app-shell {
  height: 100dvh;
  width: 100vw;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  background: var(--bg);
  color: var(--ink);
}
.app-middle {
  flex: 1;
  min-height: 0;
  display: flex;
}
.main-workspace {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  background: var(--bg);
  border-top-left-radius: var(--radius-lg);
  overflow: hidden;
}
</style>
