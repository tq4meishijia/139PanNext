<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { CircleAlert } from '@lucide/vue';
import BaseModal from './BaseModal.vue';
import { validateFileName } from '../../utils/fileOps';

const props = defineProps<{
  open: boolean;
  currentPath: string;
  existingNames: string[];
  busy?: boolean;
}>();

const emit = defineEmits<{ close: []; confirm: [name: string] }>();

const name = ref('');
const error = computed(() => (name.value === '' && !touched.value ? '' : validateFileName(name.value, props.existingNames)));
const touched = ref(false);
const canSubmit = computed(() => !validateFileName(name.value, props.existingNames) && !props.busy);

watch(
  () => props.open,
  (o) => {
    if (o) {
      name.value = '';
      touched.value = false;
    }
  },
);

function submit() {
  touched.value = true;
  if (!canSubmit.value) return;
  emit('confirm', name.value.trim());
}
</script>

<template>
  <BaseModal :open="open" title="新建文件夹" :width="420" :close-disabled="busy" @close="emit('close')">
    <div class="field-block">
      <label for="mkdir-name-field" class="field-label">文件夹名称</label>
      <input
        id="mkdir-name-field"
        v-model="name"
        class="input"
        data-testid="mkdir-input"
        placeholder="例如：项目资料"
        data-autofocus
        :disabled="busy"
        @blur="touched = true"
        @keyup.enter="submit"
      />
      <p v-if="error" class="error-text"><CircleAlert :size="14" :stroke-width="1.75" />{{ error }}</p>
      <p v-else class="muted-text">将在当前目录 {{ currentPath }} 下创建（仅个人云新版支持）</p>
    </div>
    <template #footer>
      <button type="button" class="btn btn-secondary" data-testid="modal-cancel-btn" :disabled="busy" @click="emit('close')">取消</button>
      <button
        type="button"
        class="btn btn-primary"
        data-testid="mkdir-confirm"
        :disabled="!canSubmit"
        :data-loading="busy ? 'true' : undefined"
        @click="submit"
      >
        {{ busy ? '正在创建…' : '创建' }}
      </button>
    </template>
  </BaseModal>
</template>

<style scoped>
.field-block {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}
.field-label {
  font-size: var(--text-sm);
  color: var(--ink-secondary);
}
</style>
