<script setup lang="ts">
import { ref } from 'vue';
import { Clock, Copy, ExternalLink } from '@lucide/vue';
import BaseModal from './BaseModal.vue';
import { copyText, openExternal } from '../../api/client';
import { useUiStore } from '../../stores/ui';
import { parseIpcError } from '../../utils/error';

const props = defineProps<{
  open: boolean;
  fileName: string;
  url: string;
  error?: string;
}>();

const emit = defineEmits<{ close: [] }>();

const ui = useUiStore();
const copied = ref(false);
const openHint = ref('');
const busy = ref(false);
let timer: ReturnType<typeof setTimeout> | null = null;

async function doCopy() {
  if (!props.url) return;
  try {
    await copyText(props.url);
    copied.value = true;
    ui.pushToast({ type: 'success', message: '链接已复制到剪贴板' });
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => { copied.value = false; }, 2000);
  } catch (e) {
    ui.pushToast({ type: 'error', message: `复制失败：${parseIpcError(e).message}` });
  }
}

async function openBrowser() {
  if (!props.url) return;
  openHint.value = '';
  busy.value = true;
  try {
    await openExternal(props.url);
  } catch {
    openHint.value = '未能直接调起浏览器，请点「复制链接」粘贴到浏览器打开';
  } finally {
    busy.value = false;
  }
}

function selectUrl(e: FocusEvent | MouseEvent) {
  (e.target as HTMLInputElement).select();
}
</script>

<template>
  <BaseModal :open="open" title="文件下载直链" :subtitle="fileName" :width="560" @close="emit('close')">
    <div class="link-body">
      <input
        class="input url-input selectable-text"
        data-testid="direct-link-url"
        readonly
        :value="url || (error ? '' : '正在获取直链…')"
        aria-label="下载直链 URL"
        @click="selectUrl"
        @focus="selectUrl"
      />
      <p v-if="error" class="error-text">{{ error }}</p>
      <div class="expire-line">
        <Clock :size="14" :stroke-width="1.75" />
        <span>预签名链接约 15 分钟内有效，过期后请重新获取。</span>
      </div>
      <p v-if="openHint" class="error-text">{{ openHint }}</p>
    </div>
    <template #footer>
      <button type="button" class="btn btn-ghost" data-testid="modal-cancel-btn" @click="emit('close')">关闭</button>
      <button
        type="button"
        class="btn btn-secondary"
        data-testid="direct-link-open"
        :disabled="!url || busy"
        @click="openBrowser"
      >
        <ExternalLink :size="16" :stroke-width="1.75" />
        <span>在浏览器打开</span>
      </button>
      <button
        type="button"
        class="btn btn-primary"
        data-testid="direct-link-copy"
        :disabled="!url"
        @click="doCopy"
      >
        <Copy :size="16" :stroke-width="1.75" />
        <span>{{ copied ? '已复制' : '复制链接' }}</span>
      </button>
    </template>
  </BaseModal>
</template>

<style scoped>
.link-body {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}
.url-input {
  font-family: var(--font-mono);
  font-size: var(--text-xs);
  background: var(--surface-inset);
}
.expire-line {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  font-size: var(--text-xs);
  color: var(--ink-secondary);
}
</style>
