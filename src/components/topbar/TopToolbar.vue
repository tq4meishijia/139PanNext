<script setup lang="ts">
import { computed, ref } from 'vue';
import {
  Check,
  ChevronDown,
  ClipboardPaste,
  Cloud,
  FolderPlus,
  LayoutGrid,
  List,
  LoaderCircle,
  Monitor,
  Moon,
  PanelLeft,
  Rows3,
  Search,
  Settings,
  RefreshCw,
  Sun,
  Upload,
  X,
} from '@lucide/vue';
import { useUiStore, type DensityMode, type ThemeMode } from '../../stores/ui';
import { useFilesStore } from '../../stores/files';
import { useAuthStore } from '../../stores/auth';
import { useSettingsStore } from '../../stores/settings';
import { useSearchStore } from '../../stores/search';
import { useUpdaterStore } from '../../stores/updater';
import StorageDomainSelect from './StorageDomainSelect.vue';
import AnchoredMenu from '../common/AnchoredMenu.vue';
import AccountMenu from './AccountMenu.vue';
import FloatWidgetToggle from '../../features/float/FloatWidgetToggle.vue';
import { pickUploadFiles, pickUploadFolders } from '../../api/client';
import { createClipboardScreenshotUploader } from '../../utils/clipboardUpload';

const ui = useUiStore();
const files = useFilesStore();
const auth = useAuthStore();
const settings = useSettingsStore();
const search = useSearchStore();
const updater = useUpdaterStore();

const searchRef = ref<HTMLInputElement | null>(null);
const uploadBtnRef = ref<HTMLButtonElement | null>(null);
const uploadMenuOpen = ref(false);
const densityBtnRef = ref<HTMLButtonElement | null>(null);
const densityMenuOpen = ref(false);
const themeBtnRef = ref<HTMLButtonElement | null>(null);
const themeMenuOpen = ref(false);

const densityLabel = computed(() =>
  ui.state.density === 'compact' ? '紧凑' : ui.state.density === 'relaxed' ? '宽松' : '舒适',
);
const themeLabel = computed(() =>
  ui.state.themeMode === 'system' ? '跟随系统' : ui.state.themeMode === 'dark' ? '深色' : '浅色',
);

const writeDisabledTitle = '当前存储域仅支持浏览与下载（仅个人云新版支持）';

const densities: { key: DensityMode; label: string }[] = [
  { key: 'compact', label: '紧凑（32px 行高）' },
  { key: 'comfortable', label: '舒适（36px 行高）' },
  { key: 'relaxed', label: '宽松（40px 行高）' },
];
const themes: { key: ThemeMode; label: string }[] = [
  { key: 'system', label: '跟随系统' },
  { key: 'light', label: '浅色' },
  { key: 'dark', label: '深色' },
];

/** F05：清空全局搜索（同时回到原目录视图，并清掉目录过滤词）。 */
function clearSearch() {
  search.close();
  files.state.searchQuery = '';
  searchRef.value?.focus();
}

/** F05：全盘搜索输入（防抖由 search store 负责，旧响应按请求序号丢弃）。 */
function onSearchInput(e: Event) {
  search.setQuery((e.target as HTMLInputElement).value);
}

/** F05：Enter 立即搜索（跳过防抖；输入法组合中的 Enter 不触发）。 */
function onSearchEnter(e: KeyboardEvent) {
  if (e.isComposing) return;
  search.searchNow();
}

async function emitUpload(kind: 'file' | 'folder') {
  uploadMenuOpen.value = false;
  if (kind === 'file') await filesUpload('file');
  else await filesUpload('folder');
}

async function filesUpload(kind: 'file' | 'folder') {
  try {
    const paths = kind === 'file' ? await pickUploadFiles() : await pickUploadFolders();
    if (paths.length) await files.enqueueUploadPaths(paths);
  } catch (e) {
    ui.pushToast({ type: 'error', message: '无法打开文件选择器，请在桌面客户端中使用' });
  }
}

// F22-B：上传剪贴板截图 —— 读取系统剪贴板图片 → 编码 PNG → Rust 写入临时文件并加入现有上传队列。
// 目标目录沿用当前目录（仅个人云新版可写时）；其它存储域明确默认上传到 "/"。
const clipboardUploader = createClipboardScreenshotUploader({
  onSuccess: (result) => {
    ui.pushToast({
      type: 'success',
      message: `截图已加入上传队列：${result.name} → ${result.remotePath || '/'}`,
    });
  },
  onError: (error) => {
    ui.pushToast({ type: 'error', message: error.message });
  },
});
const clipboardBusy = clipboardUploader.busy;

async function uploadClipboardScreenshot() {
  if (clipboardBusy.value) return;
  const target = files.canWrite.value ? files.currentPath.value || '/' : '/';
  await clipboardUploader.run(target);
  uploadMenuOpen.value = false;
}

defineExpose({
  focusSearch: () => {
    searchRef.value?.focus();
    searchRef.value?.select();
  },
  triggerUploadFiles: () => void filesUpload('file'),
});
</script>

<template>
  <header class="top-toolbar" data-testid="top-toolbar">
    <div class="brand">
      <Cloud :size="20" :stroke-width="1.75" class="brand-icon" />
      <span class="brand-name">139PanNext</span>
    </div>

    <button
      type="button"
      class="icon-btn"
      data-testid="sidebar-toggle-btn"
      aria-label="收起或展开侧边栏"
      title="收起/展开侧边栏 (Ctrl+B)"
      @click="ui.toggleSidebar()"
    >
      <PanelLeft :size="20" :stroke-width="1.75" />
    </button>

    <StorageDomainSelect />

    <div class="search-box">
      <Search :size="16" :stroke-width="1.75" class="search-icon" />
      <input
        ref="searchRef"
        :value="search.state.query"
        class="search-input"
        data-testid="search-input"
        type="search"
        placeholder="搜索全盘文件…"
        aria-label="搜索全盘文件"
        title="搜索个人云全盘文件，Enter 立即搜索，Esc 关闭搜索"
        autocomplete="off"
        spellcheck="false"
        :disabled="!auth.loggedIn"
        @input="onSearchInput"
        @keydown.enter.prevent="onSearchEnter"
      />
      <button
        v-if="search.state.query"
        type="button"
        class="icon-btn-sm search-clear"
        data-testid="search-clear-btn"
        aria-label="清空搜索"
        title="清空搜索"
        @click="clearSearch"
      >
        <X :size="16" :stroke-width="1.75" />
      </button>
      <span
        v-if="search.state.loading"
        class="search-spinner"
        data-testid="search-input-loading"
        aria-hidden="true"
      ></span>
    </div>

    <div class="flex-spacer" />

    <button
      type="button"
      class="btn btn-secondary"
      data-testid="new-folder-btn"
      :disabled="!files.canWrite.value"
      :title="files.canWrite.value ? '新建文件夹' : writeDisabledTitle"
      @click="files.openMkdir()"
    >
      <FolderPlus :size="16" :stroke-width="1.75" />
      <span>新建文件夹</span>
    </button>

    <div class="upload-group">
      <button
        ref="uploadBtnRef"
        type="button"
        class="btn btn-primary upload-btn"
        data-testid="upload-btn"
        :disabled="!files.canWrite.value"
        :title="files.canWrite.value ? '上传文件或文件夹 (Ctrl+U)' : writeDisabledTitle"
        aria-haspopup="menu"
        :aria-expanded="uploadMenuOpen"
        @click="uploadMenuOpen = !uploadMenuOpen"
      >
        <Upload :size="16" :stroke-width="1.75" />
        <span>上传</span>
        <ChevronDown :size="16" :stroke-width="1.75" />
      </button>
      <AnchoredMenu :open="uploadMenuOpen" :anchor="uploadBtnRef" :min-width="160" @close="uploadMenuOpen = false">
        <button
          type="button"
          class="menu-item"
          data-testid="upload-file-option"
          role="menuitem"
          @click="emitUpload('file')"
        >
          上传文件
        </button>
        <button
          type="button"
          class="menu-item"
          data-testid="upload-folder-option"
          role="menuitem"
          @click="emitUpload('folder')"
        >
          上传文件夹
        </button>
        <button
          type="button"
          class="menu-item clipboard-item"
          data-testid="upload-clipboard-option"
          role="menuitem"
          :disabled="clipboardBusy"
          :aria-busy="clipboardBusy ? 'true' : 'false'"
          title="读取系统剪贴板中的截图并上传到当前目录（Ctrl+V 粘贴图片需先复制图片）"
          @click="uploadClipboardScreenshot"
        >
          <span class="clipboard-label">
            <LoaderCircle v-if="clipboardBusy" :size="14" :stroke-width="1.75" class="spin" />
            <ClipboardPaste v-else :size="14" :stroke-width="1.75" />
            <span>{{ clipboardBusy ? '正在处理剪贴板截图…' : '上传剪贴板截图' }}</span>
          </span>
        </button>
      </AnchoredMenu>
    </div>

    <div class="seg-group" role="group" aria-label="视图切换">
      <button
        type="button"
        class="icon-btn seg-btn"
        :class="{ 'icon-btn-active': ui.state.viewMode === 'list' }"
        data-testid="view-toggle-list"
        aria-label="列表视图"
        title="列表视图"
        :aria-pressed="ui.state.viewMode === 'list'"
        @click="ui.setViewMode('list')"
      >
        <List :size="20" :stroke-width="1.75" />
      </button>
      <button
        type="button"
        class="icon-btn seg-btn"
        :class="{ 'icon-btn-active': ui.state.viewMode === 'grid' }"
        data-testid="view-toggle-grid"
        aria-label="网格视图"
        title="网格视图"
        :aria-pressed="ui.state.viewMode === 'grid'"
        @click="ui.setViewMode('grid')"
      >
        <LayoutGrid :size="20" :stroke-width="1.75" />
      </button>
    </div>

    <button
      ref="densityBtnRef"
      type="button"
      class="icon-btn"
      :title="`列表密度：当前${densityLabel}`"
      aria-label="切换列表密度"
      @click="densityMenuOpen = !densityMenuOpen"
    >
      <Rows3 :size="20" :stroke-width="1.75" />
    </button>
    <AnchoredMenu :open="densityMenuOpen" :anchor="densityBtnRef" :min-width="180" align-right @close="densityMenuOpen = false">
      <button
        v-for="d in densities"
        :key="d.key"
        type="button"
        class="menu-item"
        role="menuitemradio"
        :aria-checked="ui.state.density === d.key"
        @click="ui.setDensity(d.key); densityMenuOpen = false"
      >
        <span>{{ d.label }}</span>
        <Check v-if="ui.state.density === d.key" :size="16" :stroke-width="1.75" class="accent-ink" />
      </button>
    </AnchoredMenu>

    <button
      ref="themeBtnRef"
      type="button"
      class="icon-btn"
      :title="`主题：${themeLabel}（点击切换）`"
      :aria-label="`主题：${themeLabel}（点击切换）`"
      @click="themeMenuOpen = !themeMenuOpen"
    >
      <Monitor v-if="ui.state.themeMode === 'system'" :size="20" :stroke-width="1.75" />
      <Sun v-else-if="ui.state.themeMode === 'light'" :size="20" :stroke-width="1.75" />
      <Moon v-else :size="20" :stroke-width="1.75" />
    </button>
    <AnchoredMenu :open="themeMenuOpen" :anchor="themeBtnRef" :min-width="150" align-right @close="themeMenuOpen = false">
      <button
        v-for="t in themes"
        :key="t.key"
        type="button"
        class="menu-item"
        role="menuitemradio"
        :aria-checked="ui.state.themeMode === t.key"
        @click="ui.setTheme(t.key); themeMenuOpen = false"
      >
        <span>{{ t.label }}</span>
        <Check v-if="ui.state.themeMode === t.key" :size="16" :stroke-width="1.75" class="accent-ink" />
      </button>
    </AnchoredMenu>

    <button
      type="button"
      class="icon-btn"
      data-testid="update-entry-btn"
      aria-label="软件更新"
      title="检查软件更新"
      @click="updater.openDialog()"
    >
      <RefreshCw :size="20" :stroke-width="1.75" />
    </button>

    <button
      type="button"
      class="icon-btn"
      data-testid="settings-entry-btn"
      aria-label="设置"
      title="下载与传输设置"
      @click="settings.openDialog()"
    >
      <Settings :size="20" :stroke-width="1.75" />
    </button>

    <!-- F18：桌面悬浮窗开关（状态持久化在后端设置中） -->
    <FloatWidgetToggle />

    <!-- F07：多账号菜单（已保存账号列表 / 当前标记 / 切换 / 二次确认移除 / 添加账号走官方登录） -->
    <AccountMenu />
  </header>
</template>

<style scoped>
.top-toolbar {
  height: var(--toolbar-h);
  flex-shrink: 0;
  background: var(--surface);
  border-bottom: 1px solid var(--border-subtle);
  padding: 0 var(--space-3);
  display: flex;
  align-items: center;
  gap: 6px;
  overflow-x: auto;
  scrollbar-width: none;
}
.top-toolbar::-webkit-scrollbar {
  display: none;
}
.brand {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  margin-right: var(--space-2);
  flex-shrink: 0;
}
.brand-icon {
  color: var(--accent);
}
.brand-name {
  font-size: var(--text-lg);
  font-weight: 600;
  letter-spacing: -0.01em;
  color: var(--ink);
}
.search-box {
  position: relative;
  display: flex;
  align-items: center;
  flex: 0 1 320px;
  min-width: 140px;
  height: 32px;
  background: var(--surface);
  border: 1px solid var(--border);
  border-bottom-color: var(--border-strong);
  border-radius: var(--radius-sm);
  padding-left: 10px;
  box-shadow: inset 0 -1px 0 var(--border);
  transition: border-color var(--dur-fast) var(--ease-out);
}
.search-box:hover {
  background: var(--surface-hover);
}
.search-box:focus-within {
  border-color: var(--accent);
  border-bottom-color: var(--accent);
  background: var(--surface);
  box-shadow: inset 0 -2px 0 var(--accent);
}
.search-icon {
  color: var(--muted);
  flex-shrink: 0;
}
.search-input {
  flex: 1;
  min-width: 0;
  border: none;
  outline: none;
  background: transparent;
  color: var(--ink);
  font-size: var(--text-sm);
  padding: 0 var(--space-2);
  height: 30px;
}
.search-input::-webkit-search-cancel-button {
  display: none;
}
.search-clear {
  display: flex;
  align-items: center;
  justify-content: center;
  background: transparent;
  color: var(--muted);
  border-radius: var(--radius-sm);
  margin-right: 2px;
}
.search-clear:hover {
  background: var(--surface-hover);
  color: var(--ink);
}
.search-spinner {
  width: 14px;
  height: 14px;
  margin-right: 6px;
  flex-shrink: 0;
  border: 2px solid var(--border);
  border-top-color: var(--accent);
  border-radius: 50%;
  animation: search-spin 0.8s linear infinite;
}
@keyframes search-spin {
  to {
    transform: rotate(360deg);
  }
}
.flex-spacer {
  flex: 1;
}
.upload-group {
  display: inline-flex;
}
.seg-group {
  display: inline-flex;
  background: var(--surface-inset);
  border-radius: var(--radius-md);
  padding: 2px;
  gap: 2px;
}
.seg-btn {
  width: 30px;
  height: 28px;
}
.account-btn {
  height: 32px;
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  padding: 0 var(--space-3);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  background: var(--surface);
  color: var(--ink);
  font-size: var(--text-sm);
}
.account-btn:hover {
  background: var(--surface-hover);
}
.account-logged {
  background: var(--accent-soft);
  border-color: transparent;
  color: var(--accent-ink);
}
.status-dot {
  width: 6px;
  height: 6px;
  border-radius: var(--radius-full);
  background: var(--muted);
}
.status-dot.online {
  background: var(--success);
}
.account-label {
  max-width: 120px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.menu-item {
  width: 100%;
  height: 32px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  padding: 0 var(--space-3);
  border-radius: var(--radius-sm);
  font-size: var(--text-sm);
  color: var(--ink);
}
.menu-item:hover {
  background: var(--surface-hover);
}
.menu-item:disabled {
  cursor: progress;
  color: var(--muted);
}
.clipboard-label {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  white-space: nowrap;
}
.accent-ink {
  color: var(--accent-ink);
}
@media (max-width: 1279px) {
  .search-box {
    flex: 0 1 220px;
  }
}
@media (max-width: 1079px) {
  .brand-name {
    display: none;
  }
  .search-box {
    flex: 0 1 160px;
  }
  .new-folder-btn span {
    display: none;
  }
}
</style>
