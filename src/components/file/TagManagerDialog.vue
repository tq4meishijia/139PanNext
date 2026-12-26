<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue';
import { Check, CircleAlert, Pencil, Plus, Trash2, X } from '@lucide/vue';
import BaseModal from '../modals/BaseModal.vue';
import { MAX_TAG_NAME_CHARS, normalizeTagName, tagKey, useFavoritesStore } from '../../stores/favorites';

const favorites = useFavoritesStore();
const newName = ref('');
const error = ref('');
const editingId = ref<string | null>(null);
const editDraft = ref('');
const confirmDeleteId = ref<string | null>(null);
const editInput = ref<HTMLInputElement | null>(null);

function setEditInput(el: unknown) {
  editInput.value = (el as HTMLInputElement) || null;
}

const tags = computed(() => favorites.state.bucket.tags);
const modalOpen = computed(() => favorites.state.managerOpen);

watch(
  () => favorites.state.managerOpen,
  (open) => {
    if (open) {
      error.value = '';
      newName.value = '';
      editingId.value = null;
      editDraft.value = '';
      confirmDeleteId.value = null;
    }
  },
);

async function create() {
  const r = normalizeTagName(newName.value);
  if ('error' in r) {
    error.value = r.error;
    return;
  }
  if (tags.value.some((t) => tagKey(t.name) === tagKey(r.name))) {
    error.value = `标签「${r.name}」已存在`;
    return;
  }
  const ok = await favorites.createTag(newName.value);
  if (ok) {
    newName.value = '';
    error.value = '';
  } else {
    error.value = favorites.state.error || '新建标签失败';
  }
}

function startRename(id: string, name: string) {
  editingId.value = id;
  editDraft.value = name;
  confirmDeleteId.value = null;
  error.value = '';
  void nextTick(() => {
    editInput.value?.focus();
    editInput.value?.select();
  });
}

function cancelRename() {
  editingId.value = null;
  editDraft.value = '';
}

async function commitRename(id: string) {
  if (editingId.value !== id) return;
  const r = normalizeTagName(editDraft.value);
  if ('error' in r) {
    error.value = r.error;
    return;
  }
  if (tags.value.some((t) => t.id !== id && tagKey(t.name) === tagKey(r.name))) {
    error.value = `标签「${r.name}」已存在`;
    return;
  }
  const ok = await favorites.renameTag(id, editDraft.value);
  if (ok) {
    editingId.value = null;
    editDraft.value = '';
    error.value = '';
  } else {
    error.value = favorites.state.error || '重命名失败';
  }
}

async function doDelete(id: string) {
  const ok = await favorites.deleteTag(id);
  if (ok) {
    confirmDeleteId.value = null;
    error.value = '';
  } else {
    error.value = favorites.state.error || '删除标签失败';
  }
}

function close() {
  editingId.value = null;
  confirmDeleteId.value = null;
  error.value = '';
  newName.value = '';
  favorites.clearError();
  favorites.closeManager();
}
</script>

<template>
  <BaseModal :open="modalOpen" title="管理本机标签" :width="540" @close="close">
    <div class="manager" data-testid="tag-manager-dialog">
      <p class="fav-note" data-testid="favorites-local-notice">
        本机标签只保存在此设备，不跨设备同步，也不写回云盘。重命名不改变标签 id，已打标的文件自动跟随；删除标签会同时从所有文件上移除它（不影响收藏）。
      </p>
      <div class="new-row">
        <input
          v-model="newName"
          class="input"
          data-testid="manager-new-tag-input"
          :placeholder="`新建本机标签（最多 ${MAX_TAG_NAME_CHARS} 个字符）`"
          aria-label="新建标签名称"
          @keyup.enter="create"
        />
        <button type="button" class="btn btn-primary btn-sm" data-testid="manager-create-tag-btn" :disabled="!newName" @click="create">
          <Plus :size="14" :stroke-width="1.75" />
          <span>新建标签</span>
        </button>
      </div>
      <p v-if="error" class="error-text" role="alert" data-testid="manager-error">
        <CircleAlert :size="14" :stroke-width="1.75" />{{ error }}
      </p>
      <ul v-if="tags.length" class="tag-rows" aria-label="本机标签列表">
        <li v-for="tag in tags" :key="tag.id" class="tag-row" :data-testid="`manager-tag-row-${tag.id}`">
          <template v-if="editingId === tag.id">
            <input
              :ref="setEditInput"
              v-model="editDraft"
              class="input edit-input"
              data-testid="manager-rename-input"
              :aria-label="`重命名标签 ${tag.name}`"
              @keyup.enter="commitRename(tag.id)"
              @keyup.esc="cancelRename"
            />
            <button type="button" class="btn btn-sm btn-primary" data-testid="manager-rename-save" @click="commitRename(tag.id)">
              <Check :size="14" :stroke-width="1.75" /><span>保存</span>
            </button>
            <button type="button" class="btn btn-sm btn-ghost" data-testid="manager-rename-cancel" @click="cancelRename">
              <X :size="14" :stroke-width="1.75" /><span>取消</span>
            </button>
          </template>
          <template v-else-if="confirmDeleteId === tag.id">
            <span class="tag-label" :title="tag.name"># {{ tag.name }}</span>
            <span class="confirm-text">删除后将从 {{ favorites.tagUsageCount(tag.id) }} 个文件上移除该标签，确认？</span>
            <button type="button" class="btn btn-sm btn-danger" data-testid="manager-delete-confirm" @click="doDelete(tag.id)">确认删除</button>
            <button type="button" class="btn btn-sm btn-ghost" data-testid="manager-delete-cancel" @click="confirmDeleteId = null">取消</button>
          </template>
          <template v-else>
            <span class="tag-label" :title="tag.name"># {{ tag.name }}</span>
            <span class="tag-count">{{ favorites.tagUsageCount(tag.id) }} 个文件</span>
            <button type="button" class="btn btn-sm btn-ghost" data-testid="manager-rename-btn" :title="`重命名 ${tag.name}`" @click="startRename(tag.id, tag.name)">
              <Pencil :size="14" :stroke-width="1.75" /><span>重命名</span>
            </button>
            <button type="button" class="btn btn-sm btn-danger-text" data-testid="manager-delete-btn" :title="`删除 ${tag.name}`" @click="confirmDeleteId = tag.id; editingId = null">
              <Trash2 :size="14" :stroke-width="1.75" /><span>删除</span>
            </button>
          </template>
        </li>
      </ul>
      <p v-else class="fav-hint" data-testid="manager-empty-hint">还没有本机标签。创建一个后，可在文件右键菜单 / 批量操作栏里给文件打标签。</p>
    </div>
    <template #footer>
      <button type="button" class="btn btn-secondary" data-testid="manager-close-btn" @click="close">关闭</button>
    </template>
  </BaseModal>
</template>

<style scoped>
.manager {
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
  line-height: 1.55;
}
.fav-hint {
  margin: 0;
  color: var(--muted);
  font-size: var(--text-xs);
  line-height: 1.5;
}
.new-row {
  display: flex;
  gap: var(--space-2);
  align-items: center;
}
.new-row .input {
  flex: 1;
  min-width: 0;
}
.tag-rows {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  max-height: 300px;
  overflow-y: auto;
}
.tag-row {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-height: 40px;
  padding: var(--space-1) 0;
  border-bottom: 1px solid var(--border-subtle);
}
.tag-label {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: var(--text-sm);
  color: var(--ink);
}
.tag-count {
  flex-shrink: 0;
  color: var(--muted);
  font-size: var(--text-xs);
  font-variant-numeric: tabular-nums;
}
.edit-input {
  flex: 1;
  min-width: 0;
  height: 28px;
}
.confirm-text {
  flex: 1;
  min-width: 0;
  font-size: var(--text-xs);
  color: var(--danger-ink);
  line-height: 1.4;
}
</style>
