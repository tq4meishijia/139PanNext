<script setup lang="ts">
import { computed, onMounted, watch } from 'vue';
import { CircleAlert, Clock, Copy, Inbox, KeyRound, Link2, RefreshCw, Send, Trash2, X } from '@lucide/vue';
import { useShareManageStore } from '../../stores/shareManage';
import { useAuthStore } from '../../stores/auth';
import { useUiStore } from '../../stores/ui';
import { useFilesStore } from '../../stores/files';
import type { ShareCopyField, ShareLink, ShareTab } from '../../types/shareManage';
import {
  formatShareDate,
  shareDisplayName,
  shareExpiryText,
  shareRangeText,
  shareStatus,
} from '../../utils/shareManage';
import StatePlaceholder from '../common/StatePlaceholder.vue';

const share = useShareManageStore();
const auth = useAuthStore();
const ui = useUiStore();
const files = useFilesStore();

const tabs: { key: ShareTab; label: string }[] = [
  { key: 1, label: '我发出的' },
  { key: 2, label: '我收到的' },
];

const activeTab = computed(() => share.state.activeTab);
const tab = computed(() => share.state.tabs[share.state.activeTab]);
const rows = computed(() =>
  tab.value.items.map((link) => ({
    link,
    name: shareDisplayName(link),
    status: shareStatus(link),
    created: formatShareDate(link.createTime),
    expiry: shareExpiryText(link),
  })),
);

const isUnauth = computed(() => !auth.loggedIn.value);
const initialLoading = computed(
  () =>
    !isUnauth.value &&
    tab.value.items.length === 0 &&
    !tab.value.error &&
    (tab.value.loading || !tab.value.loaded),
);
const showError = computed(
  () => !isUnauth.value && !initialLoading.value && tab.value.items.length === 0 && !!tab.value.error,
);
const showEmpty = computed(
  () => !isUnauth.value && !initialLoading.value && !showError.value && tab.value.items.length === 0,
);
const showList = computed(() => !isUnauth.value && tab.value.items.length > 0);
const inlineError = computed(() => !isUnauth.value && tab.value.items.length > 0 && !!tab.value.error);

const report = computed(() => share.state.report);
const reportVisible = computed(() => Boolean(report.value && report.value.failed > 0));
const reportTitle = computed(() => {
  const r = report.value;
  if (!r) return '';
  if (r.succeeded > 0) {
    return `取消结果：成功 ${r.succeeded} 条，失败 ${r.failed} 条（共 ${r.total} 条）`;
  }
  return `取消失败：${r.failed} 条分享未能取消`;
});

onMounted(() => {
  if (auth.loggedIn.value) void share.openView();
});

watch(
  () => auth.loggedIn.value,
  (logged) => {
    if (logged) void share.openView();
    else share.resetAll();
  },
);

function goMyFiles(): void {
  if (files.state.domain === 'share') void files.setDomain('personal_new');
  ui.setSection('files');
}

function onRevokeLink(link: ShareLink): void {
  share.requestRevoke([{ linkId: link.linkId, name: shareDisplayName(link) }]);
}

function onRevokeSelected(): void {
  share.requestRevoke(share.selectedLinks.value.map((l) => ({ linkId: l.linkId, name: shareDisplayName(l) })));
}

function retryFailed(): void {
  const r = share.state.report;
  if (!r || !r.failures.length) return;
  share.requestRevoke(r.failures.map((f) => ({ linkId: f.linkId, name: f.name })));
}

function retryInline(): void {
  if (tab.value.errorScope === 'more') void share.loadMore();
  else void share.refresh();
}

function isCopied(linkId: string, field: ShareCopyField): boolean {
  const c = share.state.copied;
  return Boolean(c && c.linkId === linkId && c.field === field);
}
</script>

<template>
  <section class="share-page" data-testid="share-manage-page" aria-label="我的分享">
    <header class="page-header">
      <div class="page-title-box">
        <h2 class="page-title">我的分享</h2>
        <p class="page-subtitle">查看分享状态，按需复制链接与提取码，管理我发出的分享</p>
      </div>
      <div class="header-actions">
        <button
          type="button"
          class="btn btn-secondary"
          data-testid="share-refresh-btn"
          title="重新加载当前分享列表"
          :disabled="isUnauth || tab.loading"
          @click="share.refresh()"
        >
          <RefreshCw :size="16" :stroke-width="1.75" :class="{ spin: tab.loading }" />
          <span>{{ tab.loading ? '正在刷新…' : '刷新' }}</span>
        </button>
      </div>
    </header>

    <div v-if="!isUnauth" class="tab-row">
      <div class="seg-filter" role="tablist" aria-label="分享分类">
        <button
          v-for="t in tabs"
          :key="t.key"
          type="button"
          role="tab"
          class="filter-seg"
          :class="{ 'filter-active': activeTab === t.key }"
          :aria-selected="activeTab === t.key"
          :data-testid="t.key === 1 ? 'share-tab-sent' : 'share-tab-received'"
          @click="share.selectTab(t.key)"
        >
          <Send v-if="t.key === 1" :size="14" :stroke-width="1.75" />
          <Inbox v-else :size="14" :stroke-width="1.75" />
          <span>{{ t.label }}</span>
          <span v-if="share.state.tabs[t.key].loaded" class="tab-count num">{{ share.state.tabs[t.key].total }}</span>
        </button>
      </div>

      <div v-if="!isUnauth && activeTab === 1 && showList" class="tab-actions">
        <span class="select-hint muted-text">已选 <strong class="num">{{ share.selectedCount.value }}</strong> 条</span>
        <button type="button" class="btn btn-sm btn-ghost" data-testid="share-select-all" @click="share.toggleSelectAll()">
          {{ share.allSelected.value ? '取消全选' : '全选当前列表' }}
        </button>
        <button
          type="button"
          class="btn btn-sm btn-danger-outline"
          data-testid="share-revoke-selected"
          :disabled="share.selectedCount.value === 0"
          @click="onRevokeSelected"
        >
          <Trash2 :size="14" :stroke-width="1.75" />
          <span>取消所选分享</span>
        </button>
      </div>
    </div>

    <div class="share-body">
      <StatePlaceholder
        v-if="isUnauth"
        kind="unauth"
        title="登录后管理你的分享"
        description="登录中国移动云盘后可查看我发出和收到的分享，并创建或取消分享链接"
        primary-text="登录账号"
        @primary="auth.openLoginDialog()"
      />

      <template v-else>
        <div
          v-if="reportVisible && report"
          class="report-banner"
          :class="report.succeeded > 0 ? 'report-partial' : 'report-failed'"
          role="alert"
          data-testid="share-revoke-report"
        >
          <CircleAlert :size="18" :stroke-width="1.75" class="report-icon" />
          <div class="report-main">
            <div class="report-title">{{ reportTitle }}</div>
            <ul v-if="report.failures.length" class="report-failures">
              <li v-for="f in report.failures" :key="f.linkId">{{ f.name }}：{{ f.error }}</li>
            </ul>
            <div class="report-actions">
              <button
                v-if="report.failures.length"
                type="button"
                class="btn btn-sm btn-secondary"
                data-testid="share-retry-failed"
                @click="retryFailed"
              >
                重试失败项
              </button>
              <button
                type="button"
                class="btn btn-sm btn-ghost"
                data-testid="share-report-refresh"
                @click="share.refresh()"
              >
                刷新列表
              </button>
            </div>
          </div>
          <button
            type="button"
            class="icon-btn icon-btn-sm"
            aria-label="关闭取消结果提示"
            title="关闭"
            data-testid="share-dismiss-report"
            @click="share.dismissReport()"
          >
            <X :size="15" :stroke-width="1.75" />
          </button>
        </div>

        <div v-if="inlineError" class="inline-error" role="alert" data-testid="share-inline-error">
          <CircleAlert :size="16" :stroke-width="1.75" class="inline-error-icon" />
          <span class="inline-error-text">
            {{ tab.errorScope === 'more' ? '加载更多失败' : '刷新失败' }}（已保留当前列表）：{{ tab.error }}
          </span>
          <button type="button" class="btn btn-sm btn-ghost" data-testid="share-inline-retry" @click="retryInline">
            {{ tab.errorScope === 'more' ? '重试加载更多' : '重新加载' }}
          </button>
        </div>

        <div v-if="initialLoading" class="share-loading" data-testid="share-loading" role="status">
          <RefreshCw :size="18" :stroke-width="1.75" class="spin" />
          <span>正在加载{{ activeTab === 1 ? '我发出的' : '我收到的' }}分享…</span>
        </div>

        <StatePlaceholder
          v-else-if="showError"
          kind="error"
          title="分享列表加载失败"
          :description="tab.error"
          primary-text="重新加载"
          @primary="share.refresh()"
        />

        <StatePlaceholder
          v-else-if="showEmpty && activeTab === 1"
          kind="empty"
          title="还没有发出过分享"
          description="在「我的文件」中选择文件或文件夹，通过右键菜单或批量操作栏的「分享」创建分享链接"
          primary-text="去我的文件"
          @primary="goMyFiles"
        />

        <StatePlaceholder
          v-else-if="showEmpty && activeTab === 2"
          kind="empty"
          title="还没有收到分享"
          description="别人发给你的分享会显示在这里，可查看状态并复制链接与提取码；拿到链接后也可到「分享链接」中打开"
          primary-text="刷新"
          @primary="share.refresh()"
        />

        <template v-else-if="showList">
          <p v-if="activeTab === 2" class="received-hint muted-text">
            收到的分享仅展示状态与复制操作；如需浏览或下载其中的文件，请到「分享链接」粘贴链接打开。提取码请联系分享人获取。
          </p>

          <ul class="share-list" data-testid="share-list" aria-label="分享列表">
            <li
              v-for="r in rows"
              :key="r.link.linkId"
              class="share-card"
              :data-status="r.status.key"
              data-testid="share-item"
            >
              <div class="share-main">
                <input
                  v-if="activeTab === 1"
                  type="checkbox"
                  class="share-check"
                  :checked="share.state.selectedIds.includes(r.link.linkId)"
                  :aria-label="`选择分享 ${r.name}`"
                  data-testid="share-select-checkbox"
                  @change="share.toggleSelect(r.link.linkId)"
                />
                <span class="share-avatar" aria-hidden="true">
                  <Link2 :size="17" :stroke-width="1.75" />
                </span>
                <div class="share-info">
                  <div class="share-title-row">
                    <span class="share-name" :title="r.name" data-testid="share-name">{{ r.name }}</span>
                    <span class="status-badge" :class="`status-${r.status.key}`" data-testid="share-status-badge">
                      {{ r.status.label }}
                    </span>
                    <span
                      class="code-badge"
                      :class="{ 'code-on': Boolean(r.link.passwd) }"
                      data-testid="share-code-badge"
                    >
                      {{ r.link.passwd ? '需提取码' : '无需提取码' }}
                    </span>
                  </div>
                  <div class="share-meta">
                    <span class="meta-item">
                      <Clock :size="13" :stroke-width="1.75" />
                      <span>创建于 {{ r.created }}</span>
                    </span>
                    <span class="meta-item" data-testid="share-expiry">{{ r.expiry }}</span>
                    <span v-if="activeTab === 2" class="meta-item">分享人：{{ r.link.owner || '—' }}</span>
                  </div>
                </div>
              </div>

              <div class="card-actions">
                <button
                  type="button"
                  class="btn btn-sm btn-secondary"
                  data-testid="share-copy-link"
                  :disabled="!r.link.url"
                  :title="r.link.url ? '复制分享链接到剪贴板' : '服务端未返回该分享的链接'"
                  @click="share.copyLink(r.link, 'url')"
                >
                  <Copy :size="14" :stroke-width="1.75" />
                  <span>{{ isCopied(r.link.linkId, 'url') ? '已复制' : '复制链接' }}</span>
                </button>
                <button
                  v-if="r.link.passwd"
                  type="button"
                  class="btn btn-sm btn-secondary"
                  data-testid="share-copy-code"
                  title="复制提取码到剪贴板"
                  @click="share.copyLink(r.link, 'code')"
                >
                  <KeyRound :size="14" :stroke-width="1.75" />
                  <span>{{ isCopied(r.link.linkId, 'code') ? '已复制' : '复制提取码' }}</span>
                </button>
                <button
                  v-if="r.link.passwd && r.link.url"
                  type="button"
                  class="btn btn-sm btn-secondary"
                  data-testid="share-copy-both"
                  title="复制链接与提取码到剪贴板"
                  @click="share.copyLink(r.link, 'both')"
                >
                  <span>{{ isCopied(r.link.linkId, 'both') ? '已复制链接及提取码' : '复制链接及提取码' }}</span>
                </button>
                <button
                  v-if="activeTab === 1"
                  type="button"
                  class="btn btn-sm btn-danger-text"
                  data-testid="share-revoke-btn"
                  @click="onRevokeLink(r.link)"
                >
                  <Trash2 :size="14" :stroke-width="1.75" />
                  <span>取消分享</span>
                </button>
              </div>
            </li>
          </ul>

          <div class="list-footer">
            <span class="muted-text" data-testid="share-range">{{ shareRangeText(tab.items.length, tab.total) }}</span>
            <button
              v-if="tab.hasMore"
              type="button"
              class="btn btn-sm btn-secondary"
              data-testid="share-load-more"
              :disabled="tab.loadingMore || tab.loading"
              @click="share.loadMore()"
            >
              <RefreshCw :size="14" :stroke-width="1.75" :class="{ spin: tab.loadingMore }" />
              <span>{{ tab.loadingMore ? '正在加载…' : '加载更多' }}</span>
            </button>
            <span v-else class="muted-text">{{ tab.total > 0 ? '已加载全部' : '' }}</span>
          </div>
        </template>
      </template>
    </div>
  </section>
</template>

<style scoped>
.share-page {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  background: var(--bg);
}
.page-header {
  min-height: 68px;
  padding: var(--space-2) var(--space-6);
  border-bottom: 1px solid var(--border-subtle);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  flex-wrap: wrap;
}
.page-title {
  margin: 0;
  font-size: var(--text-lg);
  font-weight: 500;
  color: var(--ink);
}
.page-subtitle {
  margin: var(--space-1) 0 0;
  font-size: var(--text-xs);
  color: var(--muted);
}
.header-actions {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}
.tab-row {
  padding: var(--space-3) var(--space-6) 0;
  display: flex;
  align-items: center;
  gap: var(--space-3);
  flex-wrap: wrap;
}
.seg-filter {
  display: inline-flex;
  background: var(--surface-inset);
  padding: 2px;
  border-radius: var(--radius-md);
  gap: 2px;
}
.filter-seg {
  height: 30px;
  padding: 0 var(--space-3);
  border-radius: var(--radius-sm);
  font-size: var(--text-sm);
  color: var(--ink-secondary);
  border: 1px solid transparent;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  white-space: nowrap;
}
.filter-active {
  background: var(--surface);
  border-color: var(--border-subtle);
  color: var(--accent-ink);
  font-weight: 500;
  box-shadow: var(--shadow-card);
}
.tab-count {
  color: var(--muted);
  font-size: var(--text-xs);
}
.tab-actions {
  margin-left: auto;
  display: flex;
  align-items: center;
  gap: var(--space-1);
  flex-wrap: wrap;
}
.select-hint {
  font-size: var(--text-xs);
  white-space: nowrap;
  margin-right: var(--space-1);
}
.share-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: var(--space-3) var(--space-6) var(--space-6);
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}
.share-loading {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-2);
  padding: 56px 0;
  color: var(--muted);
  font-size: var(--text-sm);
}
.report-banner {
  display: flex;
  align-items: flex-start;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-md);
  font-size: var(--text-sm);
}
.report-partial {
  background: var(--warning-bg);
  color: var(--warning-ink);
}
.report-failed {
  background: var(--danger-bg);
  color: var(--danger-ink);
}
.report-icon {
  flex-shrink: 0;
  margin-top: 2px;
}
.report-main {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
}
.report-title {
  font-weight: 500;
  line-height: 1.5;
}
.report-failures {
  margin: 0;
  padding-left: 18px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: var(--text-xs);
  line-height: 1.6;
  word-break: break-word;
}
.report-actions {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  flex-wrap: wrap;
}
.inline-error {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-sm);
  background: var(--danger-bg);
  color: var(--danger-ink);
  font-size: var(--text-sm);
  flex-wrap: wrap;
}
.inline-error-icon {
  flex-shrink: 0;
}
.inline-error-text {
  flex: 1;
  min-width: 160px;
  word-break: break-word;
}
.received-hint {
  margin: 0;
  font-size: var(--text-xs);
  line-height: 1.6;
}
.share-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}
.share-card {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  flex-wrap: wrap;
  padding: var(--space-3);
  background: var(--surface);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-md);
}
.share-card[data-status='expired'],
.share-card[data-status='invalid'] {
  background: var(--surface-hover);
}
.share-main {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  flex: 1;
  min-width: 260px;
}
.share-check {
  width: 15px;
  height: 15px;
  flex-shrink: 0;
  accent-color: var(--accent);
}
.share-avatar {
  width: 34px;
  height: 34px;
  flex-shrink: 0;
  border-radius: var(--radius-full);
  background: var(--accent-soft);
  color: var(--accent-ink);
  display: inline-flex;
  align-items: center;
  justify-content: center;
}
.share-info {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.share-title-row {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  flex-wrap: wrap;
}
.share-name {
  font-size: var(--text-sm);
  font-weight: 500;
  color: var(--ink);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 100%;
}
.status-badge {
  font-size: var(--text-xs);
  padding: 1px 8px;
  border-radius: var(--radius-full);
  white-space: nowrap;
  line-height: 1.5;
}
.status-active {
  background: var(--success-bg);
  color: var(--success-ink);
}
.status-expired {
  background: var(--warning-bg);
  color: var(--warning-ink);
}
.status-invalid {
  background: var(--danger-bg);
  color: var(--danger-ink);
}
.code-badge {
  font-size: var(--text-xs);
  padding: 1px 8px;
  border-radius: var(--radius-full);
  background: var(--surface-inset);
  color: var(--muted);
  white-space: nowrap;
  line-height: 1.5;
}
.code-badge.code-on {
  background: var(--info-bg);
  color: var(--info-ink);
}
.share-meta {
  display: flex;
  align-items: center;
  gap: var(--space-1) var(--space-3);
  flex-wrap: wrap;
  font-size: var(--text-xs);
  color: var(--muted);
}
.meta-item {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  white-space: nowrap;
}
.card-actions {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  flex-wrap: wrap;
}
.list-footer {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-3);
  padding: var(--space-2) 0;
  font-size: var(--text-xs);
  flex-wrap: wrap;
}
</style>
