<script setup lang="ts">
import { computed, watch } from 'vue';
import {
  Check,
  CircleAlert,
  File,
  Folder,
  LoaderCircle,
  RefreshCw,
  RotateCw,
  Trash2,
  TriangleAlert,
  X,
} from '@lucide/vue';
import StatePlaceholder from '../components/common/StatePlaceholder.vue';
import RecycleConfirmDialog from '../components/modals/RecycleConfirmDialog.vue';
import { useAuthStore } from '../stores/auth';
import { useRecycleStore } from '../stores/recycle';
import { fmtSize, fmtTime } from '../utils/format';
import type { RecycleItem } from '../types/api';

const auth = useAuthStore();
const recycle = useRecycleStore();
const { state, selectedItems, selectedCount, allSelected, busy, hasMore } = recycle;

const loggedIn = computed(() => auth.loggedIn.value);

// 登录后自动加载；退出/会话失效时清空，避免残留上一账号的回收站内容。
watch(
  loggedIn,
  (ok) => {
    if (ok) void recycle.refresh();
    else recycle.reset();
  },
  { immediate: true },
);

const showInitialLoading = computed(() => state.loading && state.items.length === 0);
const showLoadError = computed(() => !state.loading && state.error !== null && state.items.length === 0);
const showEmpty = computed(() => !state.loading && state.error === null && state.hasLoaded && state.items.length === 0);
const showList = computed(() => state.items.length > 0);
const showRefreshError = computed(() => state.error !== null && state.items.length > 0);

const noticeIcon = computed(() => {
  switch (state.notice?.type) {
    case 'progress':
      return LoaderCircle;
    case 'success':
      return Check;
    case 'warning':
      return TriangleAlert;
    default:
      return CircleAlert;
  }
});

function isSelected(id: string): boolean {
  return state.selectedIds.includes(id);
}

function typeLabel(it: RecycleItem): string {
  return it.isDir ? '文件夹' : '文件';
}

function remainingText(it: RecycleItem): string {
  if (typeof it.remainingDays === 'number' && Number.isFinite(it.remainingDays)) {
    return it.remainingDays > 0 ? `剩余 ${it.remainingDays} 天` : '即将到期';
  }
  return it.remainingTime || '—';
}
</script>

<template>
  <section class="recycle-view" data-testid="recycle-view" aria-label="回收站">
    <header class="workbar">
      <h2 class="wb-title">
        <Trash2 :size="18" :stroke-width="1.9" class="wb-title-icon" />
        <span>回收站</span>
      </h2>
      <span class="wb-sub">个人云 · 删除的文件保留在这里，可在保留期内还原</span>
      <span class="wb-spacer" />
      <button
        type="button"
        class="icon-btn"
        data-testid="recycle-refresh-btn"
        title="刷新回收站 (F5)"
        aria-label="刷新回收站"
        :disabled="state.loading || busy || !loggedIn"
        @click="recycle.refresh()"
      >
        <RefreshCw :size="16" :stroke-width="1.75" :class="{ spin: state.loading }" />
      </button>
      <button
        type="button"
        class="btn btn-danger-outline btn-sm"
        data-testid="recycle-clear-btn"
        :disabled="!loggedIn || !state.items.length || busy || state.loading"
        @click="recycle.requestClear()"
      >
        <Trash2 :size="14" :stroke-width="1.9" />
        <span>清空回收站</span>
      </button>
    </header>

    <div v-if="state.notice" class="notice-wrap">
      <div
        class="notice"
        :class="`notice-${state.notice.type}`"
        :data-testid="'recycle-notice'"
        :data-type="state.notice.type"
        role="status"
        aria-live="polite"
      >
        <component
          :is="noticeIcon"
          :size="15"
          :stroke-width="1.9"
          class="notice-icon"
          :class="{ spin: state.notice.type === 'progress' }"
        />
        <div class="notice-body">
          <p class="notice-msg">{{ state.notice.message }}</p>
          <ul v-if="state.notice.details && state.notice.details.length" class="notice-details" data-testid="recycle-notice-details">
            <li v-for="(d, idx) in state.notice.details" :key="`${idx}-${d.path}`">
              <span class="notice-detail-path">{{ d.path }}</span>：{{ d.reason }}
            </li>
          </ul>
        </div>
        <button
          v-if="state.notice.type !== 'progress'"
          type="button"
          class="icon-btn icon-btn-sm notice-close"
          title="关闭提示"
          aria-label="关闭提示"
          data-testid="recycle-notice-close"
          @click="recycle.dismissNotice()"
        >
          <X :size="14" :stroke-width="1.9" />
        </button>
      </div>
    </div>

    <div class="content-area">
      <div v-if="!loggedIn" class="rc-state">
        <StatePlaceholder
          kind="unauth"
          title="登录后查看回收站"
          description="回收站属于个人云（personal_new）；登录中国移动云盘账号后，可在此查看、还原或清理回收站项目。"
          primary-text="登录账号"
          data-testid="recycle-unauth"
          @primary="auth.openLoginDialog()"
        />
      </div>

      <template v-else>
        <div v-if="showRefreshError" class="refresh-err-bar" role="alert" data-testid="recycle-refresh-error">
          <span>刷新失败：{{ state.error?.message }}（已保留上一次列表）</span>
          <button type="button" class="btn btn-ghost btn-sm" :disabled="state.loading || busy" @click="recycle.refresh()">
            重试
          </button>
        </div>

        <div v-if="showInitialLoading" class="rc-state" role="status" data-testid="recycle-loading">
          <div class="rc-loading">
            <LoaderCircle :size="18" :stroke-width="1.9" class="spin" />
            <span>正在加载回收站…</span>
          </div>
        </div>

        <div v-else-if="showLoadError" class="rc-state" role="alert" data-testid="recycle-error">
          <div class="rc-error-box">
            <CircleAlert :size="32" :stroke-width="1.75" class="rc-error-icon" />
            <h3 class="rc-error-title">回收站加载失败</h3>
            <p class="rc-error-desc">{{ state.error?.message }}</p>
            <button
              type="button"
              class="btn btn-primary"
              data-testid="recycle-retry-btn"
              @click="recycle.refresh()"
            >
              重新加载
            </button>
          </div>
        </div>

        <div v-else-if="showEmpty" class="rc-state">
          <StatePlaceholder
            kind="empty"
            title="回收站是空的"
            description="删除到回收站的个人云文件会出现在这里，可在保留期内还原。"
            primary-text=""
            data-testid="recycle-empty"
          />
        </div>

        <div v-else-if="showList" class="rc-list-wrap" data-testid="recycle-list">
          <div class="rc-toolbar">
            <span class="rc-count" data-testid="recycle-count">
              已加载 {{ state.items.length }} 项<template v-if="selectedCount > 0"> · 已选 {{ selectedCount }} 项</template>
            </span>
            <div class="rc-toolbar-actions">
              <button
                type="button"
                class="btn btn-secondary btn-sm"
                data-testid="recycle-restore-btn"
                :disabled="selectedCount === 0 || busy"
                :data-loading="state.action === 'restore' ? 'true' : undefined"
                @click="recycle.restoreSelected()"
              >
                <LoaderCircle v-if="state.action === 'restore'" :size="14" :stroke-width="1.9" class="spin" />
                <RotateCw v-else :size="14" :stroke-width="1.9" />
                <span>{{ state.action === 'restore' ? '正在还原…' : `还原${selectedCount ? `（${selectedCount}）` : ''}` }}</span>
              </button>
              <button
                type="button"
                class="btn btn-danger-outline btn-sm"
                data-testid="recycle-delete-btn"
                :disabled="selectedCount === 0 || busy"
                :data-loading="state.action === 'delete' ? 'true' : undefined"
                @click="recycle.requestDeleteForever()"
              >
                <LoaderCircle v-if="state.action === 'delete'" :size="14" :stroke-width="1.9" class="spin" />
                <Trash2 v-else :size="14" :stroke-width="1.9" />
                <span>{{ state.action === 'delete' ? '正在删除…' : `永久删除${selectedCount ? `（${selectedCount}）` : ''}` }}</span>
              </button>
              <button
                v-if="selectedCount > 0"
                type="button"
                class="btn btn-ghost btn-sm"
                data-testid="recycle-clear-selection-btn"
                :disabled="busy"
                @click="recycle.clearSelection()"
              >
                取消选择
              </button>
            </div>
          </div>

          <div class="rc-table-wrap">
            <table class="rc-table" aria-label="回收站项目">
              <colgroup>
                <col style="width: 44px" />
                <col />
                <col style="width: 96px" />
                <col style="width: 138px" />
                <col style="width: 128px" />
                <col style="width: 112px" />
              </colgroup>
              <thead>
                <tr>
                  <th class="col-check" scope="col">
                    <input
                      type="checkbox"
                      class="rc-check"
                      aria-label="全选回收站项目"
                      data-testid="recycle-select-all"
                      :checked="allSelected"
                      :indeterminate.prop="selectedCount > 0 && !allSelected"
                      :disabled="busy || state.loading"
                      @change="recycle.selectAll()"
                    />
                  </th>
                  <th scope="col">名称</th>
                  <th scope="col">大小</th>
                  <th scope="col">删除时间</th>
                  <th scope="col">删除原因</th>
                  <th scope="col">剩余保留</th>
                </tr>
              </thead>
              <tbody>
                <tr
                  v-for="it in state.items"
                  :key="it.id"
                  :class="{ selected: isSelected(it.id) }"
                  :data-testid="`recycle-row-${it.id}`"
                  :aria-selected="isSelected(it.id) ? 'true' : 'false'"
                  @click="recycle.toggleSelect(it.id)"
                >
                  <td class="col-check" @click.stop>
                    <input
                      type="checkbox"
                      class="rc-check"
                      :checked="isSelected(it.id)"
                      :disabled="busy"
                      :aria-label="`选择 ${it.name || it.id}`"
                      data-testid="recycle-row-check"
                      @change="recycle.toggleSelect(it.id)"
                    />
                  </td>
                  <td>
                    <div class="rc-name-cell" :title="`${it.name || '(未命名项目)'}（fileId: ${it.id}）`">
                      <Folder v-if="it.isDir" :size="18" :stroke-width="1.75" class="rc-item-icon rc-icon-dir" />
                      <File v-else :size="18" :stroke-width="1.75" class="rc-item-icon" />
                      <div class="rc-name-main">
                        <span class="rc-item-name">{{ it.name || '(未命名项目)' }}</span>
                        <span class="rc-item-sub">{{ typeLabel(it) }}<template v-if="it.trashPath"> · {{ it.trashPath }}</template></span>
                      </div>
                    </div>
                  </td>
                  <td class="rc-muted rc-nowrap">{{ fmtSize(it.size) }}</td>
                  <td class="rc-muted rc-nowrap" :title="it.trashedAt || undefined">{{ fmtTime(it.trashedAt) }}</td>
                  <td class="rc-muted">
                    <span class="rc-ellipsis" :title="it.trashedReason || undefined">{{ it.trashedReason || '—' }}</span>
                  </td>
                  <td class="rc-muted rc-nowrap" :title="it.remainingTime || undefined">{{ remainingText(it) }}</td>
                </tr>
              </tbody>
            </table>
          </div>

          <div class="rc-more-bar">
            <template v-if="state.moreError">
              <span class="rc-more-err" role="alert" data-testid="recycle-more-error">
                <CircleAlert :size="14" :stroke-width="1.9" />
                <span>加载更多失败：{{ state.moreError }}</span>
              </span>
              <button
                type="button"
                class="btn btn-secondary btn-sm"
                data-testid="recycle-load-more-retry"
                :disabled="state.loadingMore || state.loading || busy"
                @click="recycle.loadMore()"
              >
                重试
              </button>
            </template>
            <button
              v-else-if="hasMore"
              type="button"
              class="btn btn-secondary btn-sm rc-load-more"
              data-testid="recycle-load-more"
              :disabled="state.loadingMore || state.loading || busy"
              :data-loading="state.loadingMore ? 'true' : undefined"
              @click="recycle.loadMore()"
            >
              <LoaderCircle v-if="state.loadingMore" :size="14" :stroke-width="1.9" class="spin" />
              <span>{{ state.loadingMore ? '正在加载更多…' : '加载更多' }}</span>
            </button>
            <span v-else class="rc-all-loaded" data-testid="recycle-all-loaded">已加载全部 {{ state.items.length }} 项</span>
          </div>
        </div>

        <div v-else class="rc-state" role="status" data-testid="recycle-loading">
          <div class="rc-loading">
            <LoaderCircle :size="18" :stroke-width="1.9" class="spin" />
            <span>正在加载回收站…</span>
          </div>
        </div>
      </template>
    </div>

    <RecycleConfirmDialog
      :open="state.confirmDelete"
      mode="delete"
      :items="selectedItems"
      :busy="state.action === 'delete'"
      @close="recycle.cancelDeleteForever()"
      @confirm="recycle.confirmDeleteForever()"
    />
    <RecycleConfirmDialog
      :open="state.confirmClear"
      mode="clear"
      :items="state.items"
      :busy="state.action === 'clear'"
      @close="recycle.cancelClear()"
      @confirm="recycle.confirmClear()"
    />
  </section>
</template>

<style scoped>
.recycle-view {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  background: var(--bg);
}
.workbar {
  height: var(--workbar-h);
  flex-shrink: 0;
  padding: 0 var(--space-4);
  display: flex;
  align-items: center;
  gap: var(--space-2);
}
.wb-title {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  margin: 0;
  font-size: var(--text-lg);
  font-weight: 600;
  color: var(--ink);
  white-space: nowrap;
}
.wb-title-icon {
  color: var(--ink-secondary);
  flex-shrink: 0;
}
.wb-sub {
  font-size: var(--text-xs);
  color: var(--muted);
  margin-left: var(--space-1);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  min-width: 0;
}
.wb-spacer {
  flex: 1;
}
.notice-wrap {
  flex-shrink: 0;
  padding: 0 var(--space-4) var(--space-2);
}
.notice {
  display: flex;
  align-items: flex-start;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-md);
  font-size: var(--text-xs);
  border: 1px solid transparent;
}
.notice-progress {
  background: var(--info-bg);
  color: var(--info-ink);
}
.notice-success {
  background: var(--success-bg);
  color: var(--success-ink);
}
.notice-warning {
  background: var(--warning-bg);
  color: var(--warning-ink);
}
.notice-error {
  background: var(--danger-bg);
  color: var(--danger-ink);
}
.notice-icon {
  flex-shrink: 0;
  margin-top: 1px;
}
.notice-body {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
}
.notice-msg {
  margin: 0;
  line-height: 1.55;
  word-break: break-word;
}
.notice-details {
  margin: 0;
  padding-left: 18px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  max-height: 120px;
  overflow-y: auto;
  line-height: 1.5;
  word-break: break-word;
}
.notice-detail-path {
  font-family: var(--font-mono);
}
.notice-close {
  color: inherit;
  flex-shrink: 0;
}
.content-area {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  position: relative;
}
.refresh-err-bar {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  padding: var(--space-1) var(--space-4);
  background: var(--danger-bg);
  color: var(--danger-ink);
  font-size: var(--text-xs);
}
.rc-state {
  flex: 1;
  min-height: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  overflow-y: auto;
  padding: var(--space-6) var(--space-4);
}
.rc-loading {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  color: var(--ink-secondary);
  font-size: var(--text-sm);
}
.rc-error-box {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--space-2);
  max-width: 440px;
  text-align: center;
}
.rc-error-icon {
  color: var(--danger-ink);
}
.rc-error-title {
  margin: 0;
  font-size: var(--text-md);
  font-weight: 600;
  color: var(--ink);
}
.rc-error-desc {
  margin: 0 0 var(--space-2);
  font-size: var(--text-sm);
  color: var(--ink-secondary);
  word-break: break-word;
  line-height: 1.6;
}
.rc-list-wrap {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  padding: var(--space-1) var(--space-4) var(--space-3);
}
.rc-toolbar {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  gap: var(--space-2);
  flex-wrap: wrap;
  min-height: 28px;
}
.rc-count {
  font-size: var(--text-xs);
  color: var(--muted);
  white-space: nowrap;
}
.rc-toolbar-actions {
  margin-left: auto;
  display: flex;
  align-items: center;
  gap: var(--space-2);
  flex-wrap: wrap;
}
.rc-table-wrap {
  flex: 1;
  min-height: 0;
  overflow: auto;
  background: var(--surface);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-card);
}
.rc-table {
  width: 100%;
  min-width: 760px;
  border-collapse: separate;
  border-spacing: 0;
  table-layout: fixed;
  font-size: var(--text-sm);
}
.rc-table th {
  position: sticky;
  top: 0;
  z-index: 2;
  padding: var(--space-2) var(--space-3);
  text-align: left;
  font-size: var(--text-xs);
  font-weight: 500;
  color: var(--muted);
  background: var(--surface-inset);
  border-bottom: 1px solid var(--border);
  white-space: nowrap;
}
.rc-table td {
  padding: var(--space-2) var(--space-3);
  vertical-align: middle;
  border-bottom: 1px solid var(--border-subtle);
  color: var(--ink);
}
.rc-table tbody tr {
  cursor: pointer;
  transition: background-color var(--dur-fast) var(--ease-out);
}
.rc-table tbody tr:hover {
  background: var(--surface-hover);
}
.rc-table tbody tr.selected {
  background: var(--accent-soft);
}
.rc-table tbody tr:last-child td {
  border-bottom: none;
}
.col-check {
  text-align: center;
  padding-left: var(--space-2);
  padding-right: var(--space-2);
}
.rc-check {
  width: 15px;
  height: 15px;
  accent-color: var(--accent);
  cursor: pointer;
  vertical-align: middle;
}
.rc-check:disabled {
  cursor: not-allowed;
}
.rc-name-cell {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-width: 0;
}
.rc-item-icon {
  flex-shrink: 0;
  color: var(--icon-generic);
}
.rc-icon-dir {
  color: var(--icon-folder);
}
.rc-name-main {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
  flex: 1;
}
.rc-item-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--ink);
}
.rc-item-sub {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: var(--text-xs);
  color: var(--muted);
}
.rc-muted {
  color: var(--ink-secondary);
  font-size: var(--text-xs);
}
.rc-nowrap {
  white-space: nowrap;
}
.rc-ellipsis {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.rc-more-bar {
  flex-shrink: 0;
  min-height: 28px;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-2);
  flex-wrap: wrap;
}
.rc-all-loaded {
  font-size: var(--text-xs);
  color: var(--muted);
}
.rc-more-err {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: var(--text-xs);
  color: var(--danger-ink);
  word-break: break-word;
}
</style>
