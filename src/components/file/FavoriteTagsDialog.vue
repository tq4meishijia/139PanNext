<script setup lang="ts">
import { computed, ref } from 'vue';
import { Check, CircleAlert, Plus } from '@lucide/vue';
import BaseModal from '../modals/BaseModal.vue';
import { MAX_TAGS_PER_FILE, normalizeTagName, useFavoritesStore } from '../../stores/favorites';

const favorites = useFavoritesStore();
const newName = ref('');
const localError = ref('');

const targets = computed(() => favorites.state.tagTargets);
const modalOpen = computed(() => favorites.state.tagDialogOpen);
const title = computed(() =>
  targets.value.length > 1 ? `本机标签（已选 ${targets.value.length} 项）` : `本机标签：${targets.value[0]?.name || ''}`,
);

function stateOf(tagId: string): 'all' | 'some' | 'none' {
  if (!targets.value.length) return 'none';
  let n = 0;
  for (const t of targets.value) {
    if ((favorites.state.bucket.fileTags[t.id] || []).includes(tagId)) n++;
  }
  if (n === 0) return 'none';
  return n === targets.value.length ? 'all' : 'some';
}

async function toggleTag(tagId: string) {
  const st = stateOf(tagId);
  const on = st !== 'all'; // 全有 → 移除；部分/无 → 全部加上
  const ok = await favorites.setTagForFiles(targets.value, tagId, on);
  localError.value = ok ? '' : favorites.state.error || '标签更新失败';
}

const newNameError = computed(() => {
  if (!newName.value) return '';
  const r = normalizeTagName(newName.value);
  return 'error' in r ? r.error : '';
});

async function createAndAssign() {
  const r = normalizeTagName(newName.value);
  if ('error' in r) {
    localError.value = r.error;
    return;
  }
  const ok = await favorites.createTagAndAssign(newName.value, targets.value);
  if (ok) {
    newName.value = '';
    localError.value = '';
  } else {
    localError.value = favorites.state.error || '新建标签失败';
  }
}

function close() {
  localError.value = '';
  newName.value = '';
  favorites.clearError();
  favorites.closeTagDialog();
}
</script>

<template>
  <BaseModal :open="modalOpen" :title="title" :width="480" @close="close">
    <div class="fav-dialog" data-testid="favorite-tags-dialog">
      <p class="fav-note" data-testid="favorites-local-notice">
        本机标签只保存在此设备，不跨设备同步，也不写回云盘。
      </p>
      <p v-if="targets.length > 1" class="fav-hint">
        多选时：点击「全未选/部分选中」的标签 = 给全部所选文件加上；点击「全部已选」的标签 = 从全部所选文件移除。
      </p>
      <div v-if="favorites.state.bucket.tags.length" class="tag-list" role="group" aria-label="本机标签">
        <button
          v-for="tag in favorites.state.bucket.tags"
          :key="tag.id"
          type="button"
          class="tag-opt"
          :class="`is-${stateOf(tag.id)}`"
          role="checkbox"
          :aria-checked="stateOf(tag.id) === 'all' ? 'true' : stateOf(tag.id) === 'some' ? 'mixed' : 'false'"
          :data-testid="`tag-option-${tag.id}`"
          @click="toggleTag(tag.id)"
        >
          <span class="tag-box" aria-hidden="true">
            <Check v-if="stateOf(tag.id) === 'all'" :size="12" :stroke-width="2.5" />
            <span v-else-if="stateOf(tag.id) === 'some'" class="tag-dash" />
          </span>
          <span class="tag-name"># {{ tag.name }}</span>
          <span class="tag-count" :title="`${favorites.tagUsageCount(tag.id)} 个文件使用`">{{ favorites.tagUsageCount(tag.id) }}</span>
        </button>
      </div>
      <p v-else class="fav-hint" data-testid="tags-empty-hint">还没有本机标签，在下方创建第一个。</p>
      <div class="new-tag-row">
        <input
          v-model="newName"
          class="input"
          data-testid="new-tag-input"
          placeholder="新建本机标签（1–24 个字符）"
          aria-label="新建本机标签名称"
          @keyup.enter="createAndAssign"
        />
        <button
          type="button"
          class="btn btn-primary btn-sm"
          data-testid="new-tag-assign-btn"
          :disabled="!newName || !!newNameError"
          @click="createAndAssign"
        >
          <Plus :size="14" :stroke-width="1.75" />
          <span>新建并添加</span>
        </button>
      </div>
      <p v-if="newNameError || localError" class="error-text" role="alert" data-testid="tag-dialog-error">
        <CircleAlert :size="14" :stroke-width="1.75" />{{ newNameError || localError }}
      </p>
      <p v-else class="fav-hint">
        同名标签（忽略首尾空白与大小写）会复用已有标签；单个文件最多 {{ MAX_TAGS_PER_FILE }} 个标签。
      </p>
    </div>
    <template #footer>
      <button type="button" class="btn btn-secondary" data-testid="tag-dialog-close" @click="close">完成</button>
    </template>
  </BaseModal>
</template>

<style scoped>
.fav-dialog {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}
.fav-note {
  margin: 0;
  padding: var(--space-1) var(--space-2);
  border-radius: var(--radius-sm);
  background: var(--warning-bg);
  color: var(--warning-ink);
  font-size: var(--text-xs);
}
.fav-hint {
  margin: 0;
  color: var(--muted);
  font-size: var(--text-xs);
  line-height: 1.5;
}
.tag-list {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
  max-height: 240px;
  overflow-y: auto;
  padding: var(--space-1) 0;
}
.tag-opt {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 28px;
  padding: 0 10px;
  border-radius: 999px;
  border: 1px solid var(--border);
  background: var(--surface);
  color: var(--ink);
  font-size: var(--text-xs);
  cursor: pointer;
  max-width: 100%;
}
.tag-opt:hover {
  border-color: var(--accent);
}
.tag-opt:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 1px;
}
.tag-opt.is-all {
  background: var(--accent-soft);
  border-color: var(--accent);
  color: var(--accent-ink);
}
.tag-opt.is-some {
  border-style: dashed;
  border-color: var(--accent);
}
.tag-box {
  width: 13px;
  height: 13px;
  border-radius: 3px;
  border: 1.5px solid var(--border-strong);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  color: var(--accent);
}
.tag-opt.is-all .tag-box,
.tag-opt.is-some .tag-box {
  border-color: var(--accent);
}
.tag-dash {
  width: 7px;
  height: 2px;
  background: var(--accent);
  border-radius: 1px;
}
.tag-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.tag-count {
  color: var(--muted);
  font-variant-numeric: tabular-nums;
}
.new-tag-row {
  display: flex;
  gap: var(--space-2);
  align-items: center;
}
.new-tag-row .input {
  flex: 1;
  min-width: 0;
}
</style>
