<script setup lang="ts">
import { computed, onMounted } from 'vue';
import {
  CircleAlert,
  CircleCheck,
  Clock,
  Download,
  Info,
  Play,
  RefreshCw,
  RotateCw,
  ShieldCheck,
  TriangleAlert,
} from '@lucide/vue';
import BaseModal from './BaseModal.vue';
import { useUpdaterStore } from '../../stores/updater';

const updater = useUpdaterStore();
const { state, phase, error, modalLocked } = updater;

const info = computed(() => state.snapshot.update ?? null);
const progress = computed(() => state.snapshot.progress ?? null);
const percent = computed<number | null>(() => {
  const p = progress.value?.percent;
  return typeof p === 'number' && Number.isFinite(p) ? Math.max(0, Math.min(100, p)) : null;
});
const progressStyle = computed(() =>
  percent.value === null ? {} : { width: `${percent.value.toFixed(1)}%` },
);
const progressText = computed(() => {
  const p = progress.value;
  if (!p || p.downloadedBytes <= 0) return '正在连接并准备下载安装包…';
  if (percent.value !== null) {
    const total = p.totalBytes != null ? ` / ${formatBytes(p.totalBytes)}` : '';
    return `${percent.value.toFixed(0)}% · ${formatBytes(p.downloadedBytes)}${total}`;
  }
  return `已下载 ${formatBytes(p.downloadedBytes)} · 服务器未提供总大小`;
});
const hasActiveTasks = computed(() => (state.activity?.total ?? 0) > 0);
const isRestartConfirm = computed(() => state.confirmPurpose === 'restart');
const confirmationPending = computed(
  () =>
    state.installPending ||
    state.restartPending ||
    state.pausingTasks ||
    state.activityLoading,
);
const dialogTitle = computed(() => {
  if (!state.confirmOpen) return '软件更新';
  return isRestartConfirm.value ? '确认重启应用' : '确认安装更新';
});
const failureTitle = computed(() => {
  switch (error.value?.stage) {
    case 'download':
      return '下载更新失败';
    case 'install':
      return '安装更新失败';
    case 'restart':
      return '重启应用失败';
    case 'status':
      return '无法读取更新状态';
    default:
      return '检查更新失败';
  }
});
const failureStage = computed(() => error.value?.stage ?? 'check');
const isConfigError = computed(
  () =>
    error.value?.code === 'ERR_UPDATE_NOT_CONFIGURED' ||
    error.value?.code === 'ERR_UPDATE_CONFIG_INVALID',
);
const failureIcon = computed(() =>
  error.value?.code === 'ERR_UPDATE_ACTIVE_TASKS' ? TriangleAlert : CircleAlert,
);
const versionCaption = computed(() => {
  if (info.value) return '可用新版本';
  if (phase.value === 'readyToInstall' || phase.value === 'installing') return '已校验的新版本';
  if (phase.value === 'installedPendingRestart') return '已安装的新版本';
  return '';
});

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatDate(value: string | null | undefined): string {
  if (!value) return '';
  const parsed = new Date(value);
  if (Number.isNaN(parsed.getTime())) return value;
  return new Intl.DateTimeFormat('zh-CN', { dateStyle: 'medium' }).format(parsed);
}

function retryCheck(): void {
  void updater.check();
}

function retryDownload(): void {
  void updater.download();
}

function retryInstall(): void {
  void updater.beginInstall();
}

onMounted(() => {
  void updater.init();
});
</script>

<template>
  <BaseModal
    :open="state.dialogOpen"
    :title="dialogTitle"
    :width="540"
    :close-disabled="modalLocked"
    @close="updater.handleModalClose"
  >
    <!-- 安装确认：不关闭更新对话框，不用系统 confirm -->
    <div v-if="state.confirmOpen" class="confirm" data-testid="update-confirm">
      <div class="confirm-hero" :class="{ 'is-warning': hasActiveTasks }">
        <TriangleAlert v-if="hasActiveTasks" :size="26" />
        <RotateCw v-else-if="isRestartConfirm" :size="26" />
        <Download v-else :size="26" />
      </div>
      <h3>
        {{
          hasActiveTasks
            ? '有传输任务正在进行'
            : isRestartConfirm
              ? '确认重启应用以完成更新'
              : '确认安装此更新'
        }}
      </h3>
      <p v-if="hasActiveTasks && isRestartConfirm">
        重启会关闭 139PanNext。正在进行的上传与下载将被中断，未完成的任务不会自动恢复。
        请选择稍后重启、先暂停任务再继续，或明确选择仍然继续重启。
      </p>
      <p v-else-if="hasActiveTasks">
        安装会关闭 139PanNext 并启动安装程序。正在进行的上传与下载将被中断，未完成的任务不会自动恢复。
        请选择稍后安装、先暂停任务再继续，或明确选择仍然继续安装。
      </p>
      <p v-else-if="isRestartConfirm">
        应用将立即关闭并重新启动，以完成已安装的更新。请保存好正在编辑的内容。
      </p>
      <p v-else>
        安装程序将关闭 139PanNext 并完成更新。安装期间无法使用应用，请保存好正在编辑的内容。
      </p>

      <div v-if="state.activity" class="activity-box" data-testid="update-activity">
        <div class="activity-row">
          <span>活动上传任务</span>
          <strong data-testid="update-upload-count">{{ state.activity.uploads }}</strong>
        </div>
        <div class="activity-row">
          <span>活动下载任务</span>
          <strong data-testid="update-download-count">{{ state.activity.downloads }}</strong>
        </div>
      </div>
      <p v-if="hasActiveTasks" class="hint">
        <Info :size="16" />
        <span>
          “暂停任务并继续”只会暂停这些活动任务；待确认没有活动任务后再开始{{
            isRestartConfirm ? '重启' : '安装'
          }}。
        </span>
      </p>

      <p v-if="info && !isRestartConfirm" class="confirm-version">
        将安装版本 <strong>v{{ info.version }}</strong>（当前 v{{ state.snapshot.currentVersion }}），安装包已通过签名校验。
      </p>

      <div v-if="error" class="alert alert-warning" role="alert" data-testid="update-confirm-error">
        <TriangleAlert :size="18" />
        <span>{{ error.message }}</span>
      </div>
      <div v-if="state.activityLoading" class="state-line compact">
        <span class="spinner" aria-hidden="true"></span>
        <span>正在读取活动任务…</span>
      </div>
    </div>

    <!-- 主状态面板：所有状态都来自后端快照/事件，没有演示用计时器 -->
    <div v-else class="updater" data-testid="update-panel">
      <div v-if="state.statusError && phase === 'idle'" class="alert alert-danger" role="alert">
        <CircleAlert :size="18" />
        <div>
          <strong>暂时无法获取更新状态</strong>
          <p>{{ state.statusError.message }}</p>
          <button
            type="button"
            class="link-btn"
            :disabled="state.statusLoading"
            @click="updater.refreshStatus"
          >
            {{ state.statusLoading ? '正在重试…' : '重试读取' }}
          </button>
        </div>
      </div>

      <template v-else>
        <div
          v-if="error && phase !== 'failed' && phase !== 'notConfigured'"
          class="alert"
          :class="isConfigError ? 'alert-warning' : 'alert-warning'"
          role="alert"
          data-testid="update-notice"
        >
          <component :is="failureIcon" :size="18" />
          <span>{{ error.message }}</span>
        </div>

        <!-- 版本信息：当前版本始终展示 -->
        <section class="version-card" aria-label="版本信息">
          <div class="version-item">
            <span>当前版本</span>
            <strong data-testid="update-current-version">
              {{ state.snapshot.currentVersion ? `v${state.snapshot.currentVersion}` : '读取中…' }}
            </strong>
          </div>
          <template v-if="info">
            <div class="version-arrow" aria-hidden="true">→</div>
            <div class="version-item">
              <span>{{ versionCaption }}</span>
              <strong data-testid="update-new-version">v{{ info.version }}</strong>
            </div>
          </template>
        </section>

        <!-- 未配置：诚实说明，不尝试联网 -->
        <div v-if="phase === 'notConfigured'" class="state-block" data-testid="update-not-configured">
          <div class="state-heading">
            <ShieldCheck :size="20" />
            <strong>{{ error?.code === 'ERR_UPDATE_CONFIG_INVALID' ? '更新配置无效' : '更新服务未配置' }}</strong>
          </div>
          <p v-if="error?.code === 'ERR_UPDATE_CONFIG_INVALID'">
            {{ error.message }}
          </p>
          <p v-else>
            此构建未配置受信任的 HTTPS 更新清单与签名公钥，因此不会检查、下载或安装更新。应用不会连接任何未经配置的地址，也不会跳过签名校验。
          </p>
          <p class="hint">
            <Info :size="16" />
            <span>请从官方发布页手动下载并安装新版本；发布团队需按发布文档完成签名与清单配置。</span>
          </p>
        </div>

        <!-- 空闲 -->
        <div v-else-if="phase === 'idle'" class="state-block">
          <div class="state-heading"><Info :size="20" /><strong>仅在你主动操作时检查</strong></div>
          <p>检查更新会访问应用构建时配置的官方 HTTPS 更新清单，不会在后台自动检查、下载或安装。</p>
        </div>

        <!-- 检查中 -->
        <div v-else-if="phase === 'checking'" class="state-block" aria-live="polite" data-testid="update-checking">
          <div class="state-line">
            <span class="spinner" aria-hidden="true"></span>
            <strong>正在检查更新…</strong>
          </div>
          <p>正在读取更新清单并比较版本号。</p>
        </div>

        <!-- 已是最新 -->
        <div v-else-if="phase === 'upToDate'" class="state-block" data-testid="update-up-to-date">
          <div class="state-heading is-success">
            <CircleCheck :size="20" /><strong>已是最新版本</strong>
          </div>
          <p>当前版本 v{{ state.snapshot.currentVersion }} 已是可用版本，无需更新。</p>
        </div>

        <!-- 有新版本 / 下载中：均展示说明（纯文本，绝不 v-html） -->
        <template v-if="phase === 'available' || phase === 'downloading'">
          <section class="notes-card">
            <div class="notes-head">
              <strong>新版本说明</strong>
              <span v-if="info?.publishedAt" class="published">
                <Clock :size="14" />{{ formatDate(info.publishedAt) }}
              </span>
            </div>
            <div v-if="info?.notes" class="notes-body" data-testid="update-notes">{{ info.notes }}</div>
            <p v-else class="notes-empty">本次更新未提供版本说明。</p>
          </section>
        </template>

        <template v-if="phase === 'available'">
          <p class="hint">
            <ShieldCheck :size="16" />
            <span>下载完成后会校验安装包签名。校验通过前不会运行安装程序，也不会自动安装。</span>
          </p>
        </template>

        <!-- 正在下载：真实字节与百分比 -->
        <div v-else-if="phase === 'downloading'" class="state-block" aria-live="polite" data-testid="update-downloading">
          <div class="progress-head">
            <strong>正在下载更新</strong>
            <strong v-if="percent !== null">{{ percent.toFixed(0) }}%</strong>
          </div>
          <div
            class="progress-track"
            role="progressbar"
            aria-label="下载更新"
            aria-valuemin="0"
            aria-valuemax="100"
            :aria-valuenow="percent ?? undefined"
          >
            <div class="progress-fill" :class="{ 'is-indeterminate': percent === null }" :style="progressStyle"></div>
          </div>
          <p class="progress-text" data-testid="update-progress-text">{{ progressText }}</p>
          <p class="hint">
            <Info :size="16" />
            <span>当前不支持取消正在进行的下载。请保持应用开启，下载完成并通过签名校验后由你确认是否安装。</span>
          </p>
        </div>

        <!-- 已下载并验签，待用户确认安装 -->
        <div v-else-if="phase === 'readyToInstall'" class="state-block" data-testid="update-ready">
          <div class="state-heading is-success">
            <ShieldCheck :size="20" /><strong>更新已下载并通过签名校验</strong>
          </div>
          <p>安装前会再次检查是否有正在进行的上传或下载任务，并由你确认后才会启动安装程序。</p>
        </div>

        <!-- 安装程序启动中 -->
        <div v-else-if="phase === 'installing'" class="state-block" aria-live="polite" data-testid="update-installing">
          <div class="state-line">
            <span class="spinner" aria-hidden="true"></span>
            <strong>正在启动安装程序…</strong>
          </div>
          <p>安装程序启动后可能会关闭当前应用。请按安装程序提示完成更新；若安装程序未能启动，当前版本会保留。</p>
        </div>

        <!-- 安装器成功退出，等待重启 -->
        <div v-else-if="phase === 'installedPendingRestart'" class="state-block" data-testid="update-pending-restart">
          <div class="state-heading is-success">
            <CircleCheck :size="20" /><strong>更新已安装，待重启</strong>
          </div>
          <p>新版本将在重启 139PanNext 后生效。尚未重启前，设置中的版本号仍显示旧版本。</p>
        </div>

        <!-- 失败：保留旧版本说明 + 按失败阶段重试 -->
        <div
          v-else-if="phase === 'failed'"
          class="alert alert-danger"
          role="alert"
          data-testid="update-failed"
        >
          <component :is="failureIcon" :size="20" />
          <div>
            <strong>{{ failureTitle }}</strong>
            <p data-testid="update-error-message">{{ error?.message || '更新失败，请稍后重试。' }}</p>
            <p class="failure-note">
              {{ failureStage === 'install'
                ? '当前版本保持不变。可以重试安装；若多次失败，请重新检查下载完整安装包，或检查安装程序是否被安全软件拦截。'
                : failureStage === 'restart'
                  ? '已安装的更新仍待重启，当前运行的仍是旧版本。请确认任务状态后重新点击“立即重启”。'
                : '当前版本保持不变，你可以稍后重试。' }}
            </p>
            <p v-if="error?.code" class="error-code">错误代码：{{ error.code }}</p>
          </div>
        </div>

        <div v-if="state.statusLoading" class="refresh-line" aria-live="polite">
          <span class="spinner tiny" aria-hidden="true"></span>正在刷新状态…
        </div>
      </template>
    </div>

    <template #footer>
      <!-- 二次确认的操作栏 -->
      <div v-if="state.confirmOpen" class="footer-row">
        <button
          type="button"
          class="btn btn-secondary footer-left"
          :disabled="state.installPending || state.pausingTasks"
          @click="updater.cancelConfirm"
        >
          {{ isRestartConfirm ? '稍后重启' : '稍后安装' }}
        </button>
        <template v-if="hasActiveTasks">
          <button
            type="button"
            class="btn btn-danger-outline"
            data-testid="update-confirm-continue"
            :disabled="confirmationPending"
            @click="updater.performConfirm(true)"
          >
            {{
              state.installPending
                ? '正在启动…'
                : state.restartPending
                  ? '正在重启…'
                  : isRestartConfirm
                    ? '仍然继续重启'
                    : '仍然继续安装'
            }}
          </button>
          <button
            type="button"
            class="btn btn-primary"
            data-testid="update-confirm-pause"
            :disabled="confirmationPending"
            @click="updater.pauseAndContinue"
          >
            <span v-if="state.pausingTasks" class="spinner tiny light" aria-hidden="true"></span>
            {{ state.pausingTasks ? '正在暂停任务…' : '暂停任务并继续' }}
          </button>
        </template>
        <button
          v-else
          type="button"
          class="btn btn-primary"
          data-testid="update-confirm-continue"
          :disabled="confirmationPending"
          @click="updater.performConfirm(false)"
        >
          {{
            state.activityLoading
              ? '读取任务状态…'
              : state.installPending
                ? '正在启动安装程序…'
                : state.restartPending
                  ? '正在重启…'
                  : isRestartConfirm
                    ? '继续重启'
                    : '继续安装'
          }}
        </button>
      </div>

      <!-- 主面板底部操作 -->
      <div v-else class="footer-row">
        <template v-if="phase === 'notConfigured'">
          <button type="button" class="btn btn-primary" @click="updater.closeDialog">关闭</button>
        </template>
        <template v-else-if="state.statusError && phase === 'idle'">
          <button type="button" class="btn btn-secondary" @click="updater.closeDialog">关闭</button>
          <button
            type="button"
            class="btn btn-primary"
            :disabled="state.statusLoading"
            @click="updater.refreshStatus"
          >
            {{ state.statusLoading ? '正在重试…' : '重试' }}
          </button>
        </template>
        <template v-else-if="phase === 'idle'">
          <button type="button" class="btn btn-secondary" @click="updater.closeDialog">关闭</button>
          <button
            type="button"
            class="btn btn-primary"
            data-testid="update-check-button"
            :disabled="state.checkPending || !state.snapshot.configured"
            @click="updater.check"
          >
            <RefreshCw :size="16" />检查更新
          </button>
        </template>
        <template v-else-if="phase === 'checking'">
          <button type="button" class="btn btn-secondary" @click="updater.closeDialog">关闭</button>
          <button type="button" class="btn btn-primary" disabled>
            <span class="spinner tiny light" aria-hidden="true"></span>检查中…
          </button>
        </template>
        <template v-else-if="phase === 'upToDate'">
          <button type="button" class="btn btn-secondary" @click="updater.closeDialog">完成</button>
          <button type="button" class="btn btn-primary" :disabled="state.checkPending" @click="updater.check">
            <RefreshCw :size="16" />再次检查
          </button>
        </template>
        <template v-else-if="phase === 'available'">
          <button type="button" class="btn btn-secondary" @click="updater.closeDialog">稍后</button>
          <button
            type="button"
            class="btn btn-primary"
            data-testid="update-download-button"
            :disabled="state.downloadPending"
            @click="updater.download"
          >
            <Download :size="16" />下载更新
          </button>
        </template>
        <template v-else-if="phase === 'downloading'">
          <button type="button" class="btn btn-primary" disabled>
            <span class="spinner tiny light" aria-hidden="true"></span>下载并校验中…
          </button>
        </template>
        <template v-else-if="phase === 'readyToInstall'">
          <button type="button" class="btn btn-secondary" @click="updater.closeDialog">稍后安装</button>
          <button
            type="button"
            class="btn btn-primary"
            data-testid="update-install-button"
            :disabled="state.activityLoading || state.installPending"
            @click="updater.beginInstall"
          >
            <Play :size="16" />{{ state.activityLoading ? '读取任务状态…' : '安装更新' }}
          </button>
        </template>
        <template v-else-if="phase === 'installing'">
          <button type="button" class="btn btn-primary" disabled>
            <span class="spinner tiny light" aria-hidden="true"></span>安装程序启动中…
          </button>
        </template>
        <template v-else-if="phase === 'installedPendingRestart'">
          <button type="button" class="btn btn-secondary" :disabled="modalLocked" @click="updater.closeDialog">
            稍后重启
          </button>
          <button
            type="button"
            class="btn btn-primary"
            data-testid="update-restart-button"
            :disabled="state.restartPending || state.activityLoading"
            @click="updater.beginRestart"
          >
            <RotateCw :size="16" />{{
              state.activityLoading ? '读取任务状态…' : state.restartPending ? '正在重启…' : '立即重启'
            }}
          </button>
        </template>
        <template v-else-if="phase === 'failed'">
          <button type="button" class="btn btn-secondary" @click="updater.closeDialog">关闭</button>
          <button
            v-if="failureStage === 'download'"
            type="button"
            class="btn btn-secondary"
            :disabled="state.checkPending"
            @click="retryCheck"
          >
            重新检查
          </button>
          <button
            v-if="failureStage === 'install'"
            type="button"
            class="btn btn-primary"
            data-testid="update-retry-button"
            :disabled="state.installPending || state.activityLoading"
            @click="retryInstall"
          >
            <RotateCw :size="16" />{{ state.installPending ? '正在启动…' : '重试安装' }}
          </button>
          <button
            v-else-if="failureStage === 'download'"
            type="button"
            class="btn btn-primary"
            data-testid="update-retry-button"
            :disabled="state.downloadPending"
            @click="retryDownload"
          >
            <Download :size="16" />重试下载
          </button>
          <button
            v-else
            type="button"
            class="btn btn-primary"
            data-testid="update-retry-button"
            :disabled="state.checkPending"
            @click="retryCheck"
          >
            <RefreshCw :size="16" />重试检查
          </button>
        </template>
      </div>
    </template>
  </BaseModal>
</template>

<style scoped>
.updater,
.confirm {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.version-card {
  display: flex;
  align-items: center;
  gap: var(--space-3);
  padding: var(--space-3) var(--space-4);
  border: 1px solid var(--border-subtle);
  border-radius: 12px;
  background: var(--bg-elevated, var(--surface-hover));
}
.version-item {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.version-item span {
  font-size: var(--text-xs);
  color: var(--text-tertiary, var(--text-secondary));
}
.version-item strong {
  font-size: var(--text-lg);
  font-variant-numeric: tabular-nums;
  overflow-wrap: anywhere;
}
.version-arrow {
  color: var(--text-tertiary, var(--text-secondary));
  flex: none;
}

.state-block {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  padding: var(--space-3) var(--space-4);
  border: 1px solid var(--border-subtle);
  border-radius: 12px;
}
.state-block p,
.confirm p,
.alert p {
  margin: 0;
  color: var(--text-secondary);
  line-height: var(--leading-body);
  overflow-wrap: anywhere;
}
.state-heading,
.state-line {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  color: var(--text-primary);
}
.state-heading.is-success {
  color: var(--success-ink, var(--success));
}
.state-line.compact {
  font-size: var(--text-sm);
  color: var(--text-secondary);
}

.hint {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  font-size: var(--text-sm);
  color: var(--text-secondary);
  line-height: 1.55;
}
.hint :deep(svg) {
  flex: none;
  margin-top: 2px;
}

.notes-card {
  border: 1px solid var(--border-subtle);
  border-radius: 12px;
  overflow: hidden;
}
.notes-head {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: var(--space-2);
  padding: 10px var(--space-4);
  border-bottom: 1px solid var(--border-subtle);
  background: var(--surface-subtle, transparent);
}
.published {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  color: var(--text-tertiary, var(--text-secondary));
  font-size: var(--text-xs);
  white-space: nowrap;
}
.notes-body {
  padding: var(--space-3) var(--space-4);
  max-height: 160px;
  overflow-y: auto;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  color: var(--text-primary);
  line-height: 1.6;
  font-family: inherit;
  font-size: var(--text-sm);
  margin: 0;
}
.notes-empty {
  margin: 0;
  padding: var(--space-3) var(--space-4);
  color: var(--text-secondary);
  font-size: var(--text-sm);
}

.progress-head {
  display: flex;
  justify-content: space-between;
  align-items: center;
  font-variant-numeric: tabular-nums;
}
.progress-track {
  height: 8px;
  border-radius: 999px;
  overflow: hidden;
  background: var(--surface-active, var(--border-subtle));
}
.progress-fill {
  height: 100%;
  border-radius: inherit;
  background: var(--accent, #2563eb);
  transition: width 160ms ease-out;
}
.progress-fill.is-indeterminate {
  width: 35%;
  animation: update-indeterminate 1.3s ease-in-out infinite;
}
@keyframes update-indeterminate {
  from { transform: translateX(-100%); }
  to { transform: translateX(290%); }
}
@media (prefers-reduced-motion: reduce) {
  .progress-fill.is-indeterminate { animation: none; width: 100%; opacity: 0.5; }
  .spinner { animation: none; }
}
.progress-text {
  font-size: var(--text-sm);
  color: var(--text-secondary);
  font-variant-numeric: tabular-nums;
}

.alert {
  display: flex;
  align-items: flex-start;
  gap: var(--space-2);
  padding: 10px var(--space-3);
  border-radius: 10px;
  font-size: var(--text-sm);
  line-height: 1.6;
}
.alert :deep(svg) {
  flex: none;
  margin-top: 2px;
}
.alert strong {
  display: block;
  margin-bottom: 2px;
}
.alert-warning {
  background: var(--warning-bg);
  color: var(--warning-ink);
}
.alert-danger {
  background: var(--danger-bg);
  color: var(--danger-ink);
}
.alert-danger p {
  color: inherit;
}
.failure-note {
  margin-top: 4px !important;
  font-size: var(--text-xs);
  opacity: 0.9;
}
.error-code {
  margin-top: 4px !important;
  font-size: 11px;
  font-family: var(--font-mono, monospace);
  opacity: 0.75;
  overflow-wrap: anywhere;
}

.link-btn {
  margin-top: 2px;
  padding: 0;
  border: none;
  background: none;
  color: inherit;
  font-size: var(--text-sm);
  font-weight: 600;
  text-decoration: underline;
  cursor: pointer;
}
.link-btn:disabled {
  opacity: 0.55;
  cursor: default;
}

.confirm {
  align-items: stretch;
  gap: var(--space-3);
}
.confirm-hero {
  align-self: center;
  width: 52px;
  height: 52px;
  border-radius: 50%;
  display: grid;
  place-items: center;
  background: var(--success-bg, var(--surface-subtle));
  color: var(--success-ink, var(--success));
}
.confirm-hero.is-warning {
  background: var(--warning-bg);
  color: var(--warning-ink);
}
.confirm h3 {
  margin: 0;
  text-align: center;
  font-size: var(--text-lg);
  color: var(--text-primary);
}
.confirm > p {
  text-align: center;
}
.activity-box {
  border: 1px solid var(--border-subtle);
  border-radius: 10px;
  padding: 2px var(--space-4);
}
.activity-row {
  display: flex;
  justify-content: space-between;
  align-items: center;
  padding: 9px 0;
  font-size: var(--text-sm);
  color: var(--text-secondary);
}
.activity-row + .activity-row {
  border-top: 1px solid var(--border-subtle);
}
.activity-row strong {
  color: var(--text-primary);
  font-variant-numeric: tabular-nums;
  font-size: var(--text-md);
}
.confirm-version {
  font-size: var(--text-sm);
  color: var(--text-secondary);
}

.footer-row {
  width: 100%;
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: var(--space-2);
  flex-wrap: wrap;
}
.footer-left {
  margin-right: auto;
}
.btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  white-space: nowrap;
}
.btn:disabled {
  opacity: 0.6;
  cursor: default;
}

.spinner {
  display: inline-block;
  width: 16px;
  height: 16px;
  flex: none;
  border: 2px solid currentColor;
  border-right-color: transparent;
  border-radius: 50%;
  animation: update-spin 0.8s linear infinite;
  opacity: 0.8;
}
.spinner.tiny {
  width: 13px;
  height: 13px;
  border-width: 2px;
}
.spinner.light {
  color: currentColor;
}
@keyframes update-spin {
  to { transform: rotate(360deg); }
}
.refresh-line {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: var(--text-xs);
  color: var(--text-tertiary, var(--text-secondary));
}
</style>
