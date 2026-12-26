<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue';
import { CircleAlert, CircleCheck, LoaderCircle, Minus, Plus, RefreshCw } from '@lucide/vue';
import BaseModal from '../modals/BaseModal.vue';
import ThumbnailCacheSettings from './ThumbnailCacheSettings.vue';
import { useSettingsStore } from '../../stores/settings';
import { useUpdaterStore } from '../../stores/updater';
import { useUiStore } from '../../stores/ui';
import { transfersApi } from '../../api/transfers';
import { downloadsApi } from '../../api/downloads';
import { nativeApi } from '../../api/native';
import { notificationsApi, permissionHint } from '../../api/notifications';
import { pickDirectory } from '../../api/client';
import { formatGb } from '../../utils/format';
import { validateConcurrency } from '../../utils/downloadMeta';
import { parseIpcError } from '../../utils/error';
import PreventSleepSetting from '../../features/prevent-sleep/PreventSleepSetting.vue';
import type { TransferSettings } from '../../types/api';

const props = defineProps<{ open: boolean }>();
const emit = defineEmits<{ close: [] }>();

const settingsStore = useSettingsStore();
const updaterStore = useUpdaterStore();
const ui = useUiStore();

const form = reactive({
  downloadConcurrency: '4',
  uploadConcurrency: '2',
  defaultDownloadDir: '',
  uploadLimitKb: '0',
  downloadLimitKb: '0',
  notifyOnComplete: true,
});

const snapshot = ref('');
const loaded = ref(false);
const pathState = ref<'idle' | 'checking' | 'valid' | 'invalid'>('idle');
const pathMsg = ref('');
const normalizedDir = ref('');
const saveError = ref('');
const saving = ref(false);
const confirmDiscard = ref(false);
const pathInputRef = ref<HTMLInputElement | null>(null);
const securityNote = ref('');
const notifyHint = ref('');

function snapshotOfForm(): string {
  return JSON.stringify(form);
}

const isDirty = computed(() => loaded.value && snapshotOfForm() !== snapshot.value);

const dlConcErr = computed(() => {
  const r = validateConcurrency(form.downloadConcurrency, 1, 32);
  return r.ok ? '' : r.error;
});
const ulConcErr = computed(() => {
  const r = validateConcurrency(form.uploadConcurrency, 1, 16);
  return r.ok ? '' : r.error;
});

function validateLimitKb(field: 'uploadLimitKb' | 'downloadLimitKb'): string {
  const raw = form[field].trim();
  if (raw === '') return '限速不能为空，0 表示不限速';
  const num = Number(raw);
  if (!Number.isFinite(num) || num < 0 || !Number.isInteger(num)) return '限速必须为非负整数（KB/s）';
  if (num > 1024 * 1024) return '限速不能超过 1048576 KB/s';
  return '';
}
const ulLimitErr = computed(() => validateLimitKb('uploadLimitKb'));
const dlLimitErr = computed(() => validateLimitKb('downloadLimitKb'));

watch(
  () => props.open,
  async (o) => {
    if (o) {
      loaded.value = false;
      confirmDiscard.value = false;
      securityNote.value = '';
      nativeApi.getSecurityInfo().then((info) => {
        if (info.legacyPlaintextExists) securityNote.value = '安全提示：检测到旧版 ~/.cmcc139.json，本应用只读兼容且绝不修改它。';
        if (info.settingsCorruptRecovered) securityNote.value = '安全提示：settings.json 已损坏，原文件已备份并恢复默认设置，请重新确认下载目录与并发配置。';
      }).catch(() => {});
      void nativeApi.getAppPaths().then((p) => {
        if (p.appDataDir) securityNote.value = securityNote.value || `配置目录：${p.appDataDir}`;
      }).catch(() => {});
      saveError.value = '';
      notifyHint.value = '';
      pathState.value = 'idle';
      pathMsg.value = '';
      normalizedDir.value = '';
      let s = settingsStore.state.settings;
      try {
        s = await transfersApi.getTransferSettings();
        settingsStore.applySaved(s);
      } catch {
        // use cached settings if backend offline
      }
      form.downloadConcurrency = String(s.downloadConcurrency || 4);
      form.uploadConcurrency = String(s.uploadConcurrency || 2);
      form.defaultDownloadDir = s.defaultDownloadDir || '';
      form.uploadLimitKb = String(Math.round((s.maxUploadBps || 0) / 1024));
      form.downloadLimitKb = String(Math.round((s.maxDownloadBps || 0) / 1024));
      form.notifyOnComplete = s.notifyOnComplete !== false;
      normalizedDir.value = s.defaultDownloadDir || '';
      snapshot.value = JSON.stringify({
        downloadConcurrency: form.downloadConcurrency,
        uploadConcurrency: form.uploadConcurrency,
        defaultDownloadDir: form.defaultDownloadDir,
        uploadLimitKb: form.uploadLimitKb,
        downloadLimitKb: form.downloadLimitKb,
        notifyOnComplete: form.notifyOnComplete,
      });
      // 主动读取一次权限，被拒/未知时如实提示（失败不打断设置加载）。
      void notificationsApi
        .getState()
        .then((ns) => {
          if (props.open) notifyHint.value = permissionHint(ns.permission);
        })
        .catch(() => {});
      loaded.value = true;
    }
  },
);

function stepConcurrency(field: 'downloadConcurrency' | 'uploadConcurrency', delta: number, min: number, max: number) {
  const cur = Number(form[field]);
  const base = Number.isFinite(cur) ? cur : min;
  form[field] = String(Math.min(max, Math.max(min, Math.round(base) + delta)));
}

async function doValidatePath(pathToCheck?: string): Promise<boolean> {
  const target = (pathToCheck ?? form.defaultDownloadDir).trim();
  if (!target) {
    pathState.value = 'invalid';
    pathMsg.value = '下载目录不能为空，请输入绝对路径';
    return false;
  }
  pathState.value = 'checking';
  pathMsg.value = '正在检查目录权限与磁盘空间…';
  try {
    const res = await downloadsApi.validateDownloadDir(target);
    if (res.valid) {
      pathState.value = 'valid';
      normalizedDir.value = res.normalizedPath || target;
      pathMsg.value = res.freeBytes != null
        ? `路径有效且可写 · 剩余磁盘空间 ${formatGb(res.freeBytes)}`
        : '路径有效且可写';
      return true;
    }
    pathState.value = 'invalid';
    pathMsg.value = res.error || '目录不可写，请检查文件夹权限或换用其他目录';
    return false;
  } catch (e) {
    pathState.value = 'invalid';
    pathMsg.value = parseIpcError(e).message;
    return false;
  }
}

async function browse() {
  try {
    const picked = await pickDirectory(form.defaultDownloadDir);
    if (picked) {
      form.defaultDownloadDir = picked;
      await doValidatePath(picked);
    }
  } catch (e) {
    ui.pushToast({ type: 'error', message: parseIpcError(e).message });
  }
}

function requestClose() {
  if (saving.value) return;
  if (isDirty.value) {
    confirmDiscard.value = true;
    return;
  }
  emit('close');
}

function discardAndClose() {
  confirmDiscard.value = false;
  emit('close');
}

async function openUpdater() {
  if (saving.value || isDirty.value) return;
  settingsStore.closeDialog();
  await updaterStore.openDialog();
}

async function save() {
  if (saving.value) return;
  saveError.value = '';
  if (dlConcErr.value || ulConcErr.value) {
    saveError.value = dlConcErr.value || ulConcErr.value;
    return;
  }
  if (dlLimitErr.value || ulLimitErr.value) {
    saveError.value = dlLimitErr.value || ulLimitErr.value;
    return;
  }
  saving.value = true;
  try {
    // 仅当下载目录实际发生变更时才做路径校验，允许只修改并发或限速。
    const ok = await doValidatePath();
    if (!ok) {
      ui.pushToast({ type: 'warning', message: `路径校验未通过：${pathMsg.value}` });
      pathInputRef.value?.focus();
      return;
    }
    const payload: TransferSettings = {
      downloadConcurrency: Number(form.downloadConcurrency),
      uploadConcurrency: Number(form.uploadConcurrency),
      defaultDownloadDir: normalizedDir.value || form.defaultDownloadDir.trim(),
      maxUploadBps: Math.max(0, Number(form.uploadLimitKb) || 0) * 1024,
      maxDownloadBps: Math.max(0, Number(form.downloadLimitKb) || 0) * 1024,
      notifyOnComplete: form.notifyOnComplete,
    };
    await settingsStore.save(payload);
    snapshot.value = snapshotOfForm();
    // 开启通知时请求系统权限；权限未就绪不当作保存失败，但保持对话框展示诚实提示。
    let hint = '';
    if (payload.notifyOnComplete) {
      try {
        const ns = await notificationsApi.requestPermission();
        hint = permissionHint(ns.permission);
      } catch {
        hint = permissionHint('unknown');
      }
    }
    notifyHint.value = hint;
    if (hint) {
      ui.pushToast({ type: 'warning', message: '设置已保存，但系统通知权限未就绪，任务完成时可能不会弹窗' });
      return;
    }
    emit('close');
    ui.pushToast({ type: 'success', message: '下载/上传并发与保存路径已保存并生效' });
  } catch (e) {
    saveError.value = parseIpcError(e).message;
    ui.pushToast({ type: 'error', message: `保存设置失败：${saveError.value}` });
  } finally {
    saving.value = false;
  }
}
</script>

<template>
  <BaseModal :open="open" title="下载与传输设置" :width="560" :close-disabled="saving" @close="requestClose">
    <div class="settings-body">
      <section class="setting-block">
        <div class="conc-row">
          <span class="conc-label">同时进行的下载任务数</span>
          <div class="stepper">
            <button type="button" class="step-btn" :disabled="Number(form.downloadConcurrency) <= 1" aria-label="减少下载并发" @click="stepConcurrency('downloadConcurrency', -1, 1, 32)">
              <Minus :size="14" :stroke-width="1.75" />
            </button>
            <input
              v-model="form.downloadConcurrency"
              type="number"
              min="1"
              max="32"
              class="input conc-input"
              data-testid="download-concurrency-input"
              aria-label="同时进行的下载任务数"
            />
            <button type="button" class="step-btn" :disabled="Number(form.downloadConcurrency) >= 32" aria-label="增加下载并发" @click="stepConcurrency('downloadConcurrency', 1, 1, 32)">
              <Plus :size="14" :stroke-width="1.75" />
            </button>
          </div>
          <span class="conc-unit">个任务（1–32）</span>
        </div>
        <p v-if="dlConcErr" class="error-text">{{ dlConcErr }}</p>
        <p v-else class="muted-text">超出并发数的新任务自动排队，点「保存并生效」后立即应用。</p>
      </section>

      <section class="setting-block">
        <div class="conc-row">
          <span class="conc-label">同时上传的任务数</span>
          <div class="stepper">
            <button type="button" class="step-btn" :disabled="Number(form.uploadConcurrency) <= 1" aria-label="减少上传并发" @click="stepConcurrency('uploadConcurrency', -1, 1, 16)">
              <Minus :size="14" :stroke-width="1.75" />
            </button>
            <input
              v-model="form.uploadConcurrency"
              type="number"
              min="1"
              max="16"
              class="input conc-input"
              data-testid="upload-concurrency-input"
              aria-label="同时上传的任务数"
            />
            <button type="button" class="step-btn" :disabled="Number(form.uploadConcurrency) >= 16" aria-label="增加上传并发" @click="stepConcurrency('uploadConcurrency', 1, 1, 16)">
              <Plus :size="14" :stroke-width="1.75" />
            </button>
          </div>
          <span class="conc-unit">个任务（1–16）</span>
        </div>
        <p v-if="ulConcErr" class="error-text">{{ ulConcErr }}</p>
        <p v-else class="muted-text">独立于下载并发，上传任务互不占下载队列名额，保存后立即生效。</p>
      </section>

      <section class="setting-block">
        <label for="default-dl-path" class="path-label">默认下载路径</label>
        <div class="path-row">
          <input
            id="default-dl-path"
            ref="pathInputRef"
            v-model="form.defaultDownloadDir"
            class="input"
            data-testid="default-download-path-input"
            placeholder="选择或输入默认下载目录绝对路径"
            @input="pathState = 'idle'"
          />
          <button type="button" class="btn btn-secondary" data-testid="browse-download-dir-btn" :disabled="saving" @click="browse">浏览…</button>
          <button
            type="button"
            class="btn btn-secondary"
            data-testid="validate-path-btn"
            :disabled="pathState === 'checking'"
            @click="doValidatePath()"
          >
            校验路径
          </button>
        </div>
        <div class="path-msg-row" data-testid="path-validation-msg">
          <LoaderCircle v-if="pathState === 'checking'" :size="14" class="spin" />
          <CircleCheck v-else-if="pathState === 'valid'" :size="14" :stroke-width="1.75" class="ok-icon" />
          <CircleAlert v-else-if="pathState === 'invalid'" :size="14" :stroke-width="1.75" class="err-icon" />
          <span
            v-if="pathMsg"
            :class="{ 'msg-ok': pathState === 'valid', 'error-text': pathState === 'invalid', 'msg-muted': pathState === 'checking' }"
            :data-testid="pathState === 'invalid' ? 'path-validation-error' : undefined"
          >{{ pathMsg }}</span>
        </div>
      </section>

      <section class="limit-block">
        <label class="limit-item">上传限速（KB/s，0 不限速）<input v-model="form.uploadLimitKb" type="number" min="0" class="input limit-input" /></label>
        <label class="limit-item">下载限速（KB/s，0 不限速）<input v-model="form.downloadLimitKb" type="number" min="0" class="input limit-input" /></label>
        <p v-if="ulLimitErr || dlLimitErr" class="error-text">{{ ulLimitErr || dlLimitErr }}</p>
      </section>

      <section class="setting-block">
        <label class="notify-row" for="notify-on-complete">
          <input
            id="notify-on-complete"
            v-model="form.notifyOnComplete"
            type="checkbox"
            class="notify-checkbox"
            data-testid="notify-on-complete-toggle"
          />
          <span class="notify-text">
            <span class="notify-title">任务完成通知</span>
            <span class="muted-text">上传或下载任务完成/失败时发送 Windows 系统通知；多项任务会合并提醒，避免批量完成时连续弹窗。</span>
          </span>
        </label>
        <p
          v-if="notifyHint && form.notifyOnComplete"
          class="notify-hint"
          role="status"
          data-testid="notify-permission-hint"
        >{{ notifyHint }}</p>
      </section>
      <PreventSleepSetting />
      <!-- F22-A：缩略图磁盘缓存（占用/命中统计 + 清空），独立读写自己的统计命令 -->
      <ThumbnailCacheSettings />

      <div v-if="confirmDiscard" class="discard-bar" role="alert">
        <span>有未保存的更改，确定放弃并关闭吗？</span>
        <div class="discard-actions">
          <button type="button" class="btn btn-sm btn-secondary" @click="confirmDiscard = false">继续编辑</button>
          <button type="button" class="btn btn-sm btn-danger" @click="discardAndClose">放弃更改并关闭</button>
        </div>
      </div>

      <p v-if="saveError" class="error-text">{{ saveError }}</p>
      <p v-if="securityNote" class="muted-text">{{ securityNote }}</p>

      <section class="setting-block updater-entry" aria-label="关于与更新">
        <div class="updater-entry-text">
          <strong>软件更新</strong>
          <span>仅在主动点击时检查，不会后台自动下载或安装。</span>
        </div>
        <button
          type="button"
          class="btn btn-sm btn-secondary"
          data-testid="settings-open-updater-btn"
          :disabled="saving || isDirty"
          :title="isDirty ? '请先保存或放弃当前设置更改' : undefined"
          @click="openUpdater"
        >
          <RefreshCw :size="14" />检查更新…
        </button>
      </section>
    </div>

    <template #footer>
      <div class="footer-left">
        <span v-if="isDirty" class="unsaved-badge" data-testid="settings-unsaved-badge">未保存的更改</span>
      </div>
      <button type="button" class="btn btn-secondary" data-testid="settings-cancel-btn" :disabled="saving" @click="requestClose">取消</button>
      <button
        type="button"
        class="btn btn-primary"
        data-testid="save-settings-btn"
        :disabled="saving"
        :data-loading="saving ? 'true' : undefined"
        @click="save"
      >
        {{ saving ? '正在保存…' : '保存并生效' }}
      </button>
    </template>
  </BaseModal>
</template>

<style scoped>
.settings-body {
  display: flex;
  flex-direction: column;
  gap: var(--space-4);
}
.setting-block {
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
}
.conc-row {
  display: flex;
  align-items: center;
  gap: var(--space-3);
}
.conc-label {
  width: 150px;
  font-size: var(--text-sm);
  color: var(--ink);
  font-weight: 500;
}
.stepper {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
}
.step-btn {
  width: 32px;
  height: 32px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--surface);
  color: var(--ink);
}
.step-btn:hover:not(:disabled) {
  background: var(--surface-hover);
}
.conc-input {
  width: 64px;
  text-align: center;
  font-variant-numeric: tabular-nums;
}
.conc-unit {
  font-size: var(--text-xs);
  color: var(--muted);
}
.path-label {
  font-size: var(--text-sm);
  color: var(--ink);
  font-weight: 500;
}
.path-row {
  display: flex;
  gap: var(--space-2);
  margin-top: var(--space-1);
}
.path-msg-row {
  min-height: 20px;
  display: flex;
  align-items: center;
  gap: var(--space-1);
  font-size: var(--text-xs);
}
.msg-ok {
  color: var(--success-ink);
}
.ok-icon {
  color: var(--success-ink);
}
.err-icon {
  color: var(--danger-ink);
}
.msg-muted {
  color: var(--muted);
}
.limit-block {
  display: flex;
  gap: var(--space-3);
}
.limit-item {
  flex: 1;
  font-size: var(--text-xs);
  color: var(--ink-secondary);
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
}
.limit-input {
  width: 100%;
}
.notify-row {
  display: flex;
  align-items: flex-start;
  gap: var(--space-2);
  cursor: pointer;
}
.notify-checkbox {
  margin-top: 2px;
  width: 16px;
  height: 16px;
  accent-color: var(--accent, #0a84ff);
  flex-shrink: 0;
}
.notify-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.notify-title {
  font-size: var(--text-sm);
  color: var(--ink);
  font-weight: 500;
}
.notify-hint {
  margin: 0;
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-sm);
  background: var(--warning-bg);
  color: var(--warning-ink);
  font-size: var(--text-xs);
  line-height: 1.5;
}
.unsaved-badge {
  display: inline-flex;
  padding: var(--space-1) var(--space-2);
  border-radius: var(--radius-sm);
  background: var(--warning-bg);
  color: var(--warning-ink);
  font-size: var(--text-xs);
}
.footer-left {
  margin-right: auto;
}
.updater-entry {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  flex-wrap: wrap;
}
.updater-entry-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
  flex: 1;
}
.updater-entry-text strong {
  color: var(--text-primary);
  font-size: var(--text-sm);
}
.updater-entry-text span {
  color: var(--text-secondary);
  font-size: var(--text-xs);
}
.discard-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-3);
  background: var(--warning-bg);
  color: var(--warning-ink);
  border-radius: var(--radius-sm);
  font-size: var(--text-xs);
}
.discard-actions {
  display: flex;
  gap: var(--space-1);
}
</style>
