<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { CircleAlert } from '@lucide/vue';
import BaseModal from '../modals/BaseModal.vue';
import { parseUrlInput } from '../../utils/downloadMeta';
import { parseIpcError } from '../../utils/error';
import { useDownloadStore } from '../../stores/downloads';
import { useUiStore } from '../../stores/ui';
import { downloadsApi } from '../../api/downloads';
import { pickDirectory } from '../../api/client';

const props = defineProps<{
  open: boolean;
  defaultDir: string;
}>();

const emit = defineEmits<{ close: [] }>();

const downloads = useDownloadStore();
const ui = useUiStore();

const text = ref('');
const dir = ref('');
const busy = ref(false);
const submitError = ref('');
const partialFailures = ref<{ path: string; reason: string }[]>([]);

const parsed = computed(() => parseUrlInput(text.value));
const hintMsg = computed(() => {
  const p = parsed.value;
  if (p.invalidLines.length) {
    const lines = p.invalidLines.slice(0, 3).map((l) => `第 ${l.line} 行`).join('、');
    return `${lines} 不是有效的 http(s) 链接`;
  }
  const base = `已识别 ${p.urls.length} 个有效链接`;
  if (p.duplicateCount > 0) return `${base} · 包含重复链接，已自动去重 ${p.duplicateCount} 条`;
  return base;
});

watch(
  () => props.open,
  async (o) => {
    if (o) {
      submitError.value = '';
      partialFailures.value = [];
      busy.value = false;
      dir.value = props.defaultDir || downloadsDirFallback();
      if (!dir.value) {
        try {
          dir.value = await downloadsApi.getDownloadDir();
        } catch {
          // leave editable empty or settings default
        }
      }
    }
  },
);

function downloadsDirFallback(): string {
  return dir.value || props.defaultDir || '';
}

async function browse() {
  try {
    const picked = await pickDirectory(dir.value);
    if (picked) dir.value = picked;
  } catch (e) {
    ui.pushToast({ type: 'error', message: parseIpcError(e).message });
  }
}

async function submit() {
  if (busy.value || parsed.value.invalidLines.length || !parsed.value.urls.length || !dir.value.trim()) return;
  busy.value = true;
  submitError.value = '';
  partialFailures.value = [];
  try {
    const res = await downloads.addUrlDownloads(parsed.value.urls, dir.value.trim());
    if (res.failed.length === 0) {
      ui.pushToast({ type: 'success', message: `已添加 ${res.gids.length || parsed.value.urls.length} 个下载任务` });
      text.value = '';
      downloads.state.filter = 'all';
      emit('close');
    } else if (res.gids.length > 0) {
      partialFailures.value = res.failed.map((f) => ({ path: f.path, reason: parseIpcError(f.error).message }));
      submitError.value = `部分任务创建成功（${res.gids.length} 个），失败 ${res.failed.length} 个：${partialFailures.value[0].reason}`;
      ui.pushToast({ type: 'warning', message: submitError.value });
      downloads.state.filter = 'all';
    } else {
      submitError.value = `任务启动失败：${res.failed[0] ? parseIpcError(res.failed[0].error).message : '请检查链接是否有效'}`;
      ui.pushToast({ type: 'error', message: submitError.value });
    }
  } catch (e) {
    const p = parseIpcError(e);
    if (p.code === 'ERR_ARIA2_CONNECT' || downloads.showBanner.value) {
      submitError.value = 'aria2 引擎未连接，任务未创建。请先点击「重启引擎」或稍后重试';
    } else {
      submitError.value = p.message;
    }
    ui.pushToast({ type: 'error', message: submitError.value, actionLabel: '打开设置', actionKey: 'open-settings' });
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <BaseModal :open="open" title="添加链接任务" :width="560" :close-disabled="busy" @close="emit('close')">
    <div class="form-stack">
      <div class="field-group">
        <label for="dl-url-textarea" class="field-label">下载链接（每行一个，支持 http:// 或 https://）</label>
        <textarea
          id="dl-url-textarea"
          v-model="text"
          rows="5"
          class="input url-area"
          data-testid="download-url-input"
          placeholder="https://example.com/file.zip&#10;https://example.com/archive.7z"
          :disabled="busy"
          data-autofocus
        />
        <div
          class="validation-hint"
          :class="{ 'error-text': parsed.invalidLines.length > 0, 'muted-text': parsed.invalidLines.length === 0 }"
          data-testid="url-validation-hint"
        >
          {{ hintMsg }}
        </div>
      </div>

      <div class="field-group">
        <label for="dl-save-dir" class="field-label">保存目录</label>
        <div class="dir-row">
          <input id="dl-save-dir" v-model="dir" class="input" data-testid="download-save-dir-input" :disabled="busy" />
          <button type="button" class="btn btn-secondary" data-testid="download-save-dir-browse" :disabled="busy" @click="browse">
            浏览…
          </button>
        </div>
        <p class="muted-text">文件将保存到此目录，同名文件将自动追加 (1) 避免覆盖</p>
      </div>

      <div v-if="submitError" class="error-box" role="alert">
        <CircleAlert :size="16" :stroke-width="1.75" />
        <div>
          <div>{{ submitError }}</div>
          <ul v-if="partialFailures.length" class="fail-list">
            <li v-for="(f, i) in partialFailures" :key="i">{{ f.path }}：{{ f.reason }}</li>
          </ul>
        </div>
      </div>
    </div>

    <template #footer>
      <button type="button" class="btn btn-secondary" data-testid="modal-cancel-btn" :disabled="busy" @click="emit('close')">取消</button>
      <button
        type="button"
        class="btn btn-primary"
        data-testid="add-download-confirm-btn"
        :disabled="busy || parsed.invalidLines.length > 0 || !parsed.urls.length || !dir.trim()"
        :data-loading="busy ? 'true' : undefined"
        @click="submit"
      >
        {{ busy ? '正在创建任务…' : '开始下载' }}
      </button>
    </template>
  </BaseModal>
</template>

<style scoped>
.form-stack {
  display: flex;
  flex-direction: column;
  gap: var(--space-4);
}
.field-group {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}
.field-label {
  font-size: var(--text-sm);
  color: var(--ink-secondary);
}
.url-area {
  font-family: var(--font-mono);
  font-size: var(--text-xs);
  line-height: var(--leading-body);
}
.validation-hint {
  font-size: var(--text-xs);
}
.dir-row {
  display: flex;
  gap: var(--space-2);
}
.error-box {
  display: flex;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-3);
  background: var(--danger-bg);
  color: var(--danger-ink);
  border-radius: var(--radius-sm);
  font-size: var(--text-xs);
}
.fail-list {
  margin: var(--space-1) 0 0;
  padding-left: var(--space-4);
  max-height: 100px;
  overflow-y: auto;
}
</style>
