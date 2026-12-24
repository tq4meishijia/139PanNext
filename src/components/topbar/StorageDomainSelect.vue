<script setup lang="ts">
import { computed, ref } from 'vue';
import { ChevronDown, Check } from '@lucide/vue';
import type { StorageDomain } from '../../types/api';
import { DOMAIN_LABELS, useFilesStore } from '../../stores/files';
import AnchoredMenu from '../common/AnchoredMenu.vue';

const files = useFilesStore();
const open = ref(false);
const triggerRef = ref<HTMLElement | null>(null);
const cloudDraft = ref(files.state.cloudId);

const domains: { key: StorageDomain; label: string }[] = [
  { key: 'personal_new', label: DOMAIN_LABELS.personal_new },
  { key: 'personal', label: DOMAIN_LABELS.personal },
  { key: 'family', label: DOMAIN_LABELS.family },
  { key: 'group', label: DOMAIN_LABELS.group },
  { key: 'share', label: DOMAIN_LABELS.share },
];

const currentLabel = computed(() => DOMAIN_LABELS[files.state.domain]);
const showCloudId = computed(() => files.state.domain === 'family' || files.state.domain === 'group');

async function choose(d: StorageDomain) {
  open.value = false;
  await files.setDomain(d);
}

function commitCloudId() {
  if (cloudDraft.value.trim() !== files.state.cloudId) {
    void files.setCloudId(cloudDraft.value);
  }
}
</script>

<template>
  <div class="domain-wrap">
    <button
      ref="triggerRef"
      type="button"
      class="domain-trigger"
      data-testid="storage-domain-select"
      aria-haspopup="menu"
      :aria-expanded="open"
      title="切换存储域"
      @click="open = !open"
    >
      <span class="domain-text">{{ currentLabel }}</span>
      <ChevronDown :size="16" :stroke-width="1.75" />
    </button>
    <input
      v-if="showCloudId"
      v-model="cloudDraft"
      class="input cloud-id-input"
      data-testid="cloud-id-input"
      placeholder="cloudID（家庭/共享群）"
      title="当前存储域的 cloudID，可留空使用默认"
      @keydown.enter="commitCloudId"
      @blur="commitCloudId"
    />
    <AnchoredMenu :open="open" :anchor="triggerRef" :min-width="176" @close="open = false">
      <button
        v-for="d in domains"
        :key="d.key"
        type="button"
        class="menu-option"
        data-testid="storage-domain-option"
        :data-value="d.key"
        role="menuitemradio"
        :aria-checked="files.state.domain === d.key"
        @click="choose(d.key)"
      >
        <span>{{ d.label }}</span>
        <Check v-if="files.state.domain === d.key" :size="16" :stroke-width="1.75" class="check-icon" />
      </button>
    </AnchoredMenu>
  </div>
</template>

<style scoped>
.domain-wrap {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}
.domain-trigger {
  width: 176px;
  height: 32px;
  display: inline-flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 var(--space-2);
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--surface);
  color: var(--ink);
  font-size: var(--text-sm);
}
.domain-trigger:hover {
  background: var(--surface-hover);
}
.domain-text {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.cloud-id-input {
  width: 148px;
}
.menu-option {
  width: 100%;
  height: 32px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 var(--space-3);
  border-radius: var(--radius-sm);
  font-size: var(--text-sm);
  color: var(--ink);
}
.menu-option:hover {
  background: var(--surface-hover);
}
.check-icon {
  color: var(--accent-ink);
}
</style>
