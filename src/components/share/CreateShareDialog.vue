<script setup lang="ts">
import { computed } from 'vue';
import { Check, Copy, FileText, Folder, KeyRound, LoaderCircle } from '@lucide/vue';
import BaseModal from '../modals/BaseModal.vue';
import {
  SHARE_EXPIRES_OPTIONS,
  SHARE_PASSWORD_OPTIONS,
  useShareManageStore,
} from '../../stores/shareManage';

const share = useShareManageStore();
const expiresOptions = SHARE_EXPIRES_OPTIONS;
const passwordOptions = SHARE_PASSWORD_OPTIONS;

const create = computed(() => share.state.create);
const result = computed(() => share.state.create.result);
const previewItems = computed(() => share.state.create.items.slice(0, 5));
const moreCount = computed(() => Math.max(0, share.state.create.items.length - 5));
const subtitle = computed(() =>
  share.state.create.items.length ? `将 ${share.state.create.items.length} 个文件或文件夹生成一个分享链接` : '选择要分享的文件或文件夹',
);

function selectOnFocus(e: Event): void {
  const el = e.target as HTMLInputElement | null;
  if (el && typeof el.select === 'function') el.select();
}
</script>

<template>
  <BaseModal
    :open="create.open"
    :title="result ? '分享已创建' : '创建分享链接'"
    :subtitle="result ? '请复制并妥善保存链接与提取码' : subtitle"
    :width="520"
    :close-disabled="create.submitting"
    data-testid="create-share-dialog"
    @close="share.closeCreate()"
  >
    <template v-if="!result">
      <div class="target-list" data-testid="create-share-targets">
        <div class="field-label">将分享以下 {{ create.items.length }} 项</div>
        <ul class="target-items">
          <li v-for="it in previewItems" :key="it.id" class="target-item">
            <Folder v-if="it.isDir" :size="16" :stroke-width="1.75" class="target-icon folder" />
            <FileText v-else :size="16" :stroke-width="1.75" class="target-icon" />
            <span class="target-name" :title="it.name">{{ it.name }}</span>
          </li>
          <li v-if="moreCount > 0" class="target-more muted-text">… 以及另外 {{ moreCount }} 项</li>
        </ul>
      </div>

      <fieldset class="form-field" :disabled="create.submitting">
        <legend class="field-label">有效期</legend>
        <div class="choice-grid" role="radiogroup" aria-label="分享有效期">
          <label
            v-for="opt in expiresOptions"
            :key="opt.value"
            class="choice-card"
            :class="{ selected: create.expires === opt.value }"
            :data-testid="'share-expires-' + opt.value"
          >
            <input
              v-model="create.expires"
              type="radio"
              name="share-expires"
              :value="opt.value"
              :disabled="create.submitting"
            />
            <span class="choice-body">
              <span class="choice-label">{{ opt.label }}</span>
              <span class="choice-hint">{{ opt.hint }}</span>
            </span>
          </label>
        </div>
      </fieldset>

      <fieldset class="form-field" :disabled="create.submitting">
        <legend class="field-label">提取码</legend>
        <div class="choice-grid" role="radiogroup" aria-label="提取码方式">
          <label
            v-for="opt in passwordOptions"
            :key="opt.value"
            class="choice-card"
            :class="{ selected: create.password === opt.value }"
            :data-testid="'share-password-' + opt.value"
          >
            <input
              v-model="create.password"
              type="radio"
              name="share-password"
              :value="opt.value"
              :disabled="create.submitting"
            />
            <span class="choice-body">
              <span class="choice-label">{{ opt.label }}</span>
              <span class="choice-hint">{{ opt.hint }}</span>
            </span>
          </label>
        </div>
      </fieldset>

      <p class="form-note muted-text">
        创建后分享立即生效，对方可通过链接访问；请勿在公共设备上保留分享信息。
      </p>
      <p v-if="create.error" class="error-text form-error" role="alert" data-testid="create-share-error">
        {{ create.error }}
      </p>
    </template>

    <template v-else>
      <div class="create-success" data-testid="create-share-result">
        <div class="success-head">
          <span class="success-icon" aria-hidden="true">
            <Check :size="18" :stroke-width="2.25" />
          </span>
          <div>
            <div class="success-title">分享链接已生成</div>
            <div class="muted-text success-desc">
              已分享 {{ create.items.length }} 项。列表不展示链接与提取码明文，关闭后仍可在「我发出的」中按需复制。
            </div>
          </div>
        </div>

        <div class="result-field">
          <label class="field-label" for="created-share-url">分享链接</label>
          <div class="result-row">
            <input
              id="created-share-url"
              class="input result-input"
              data-testid="created-share-url"
              :value="result.linkUrl"
              readonly
              autocomplete="off"
              spellcheck="false"
              aria-label="新创建的分享链接"
              @focus="selectOnFocus"
              @click="selectOnFocus"
            />
            <button
              type="button"
              class="btn btn-secondary result-copy"
              data-testid="created-copy-url"
              @click="share.copyCreated('url')"
            >
              <Copy :size="14" :stroke-width="1.75" />
              <span>{{ create.copied === 'url' ? '已复制' : '复制链接' }}</span>
            </button>
          </div>
        </div>

        <div class="result-field">
          <div class="field-label">提取码</div>
          <div v-if="result.passwd" class="result-row">
            <input
              class="input result-input code-input"
              data-testid="created-share-code"
              :value="result.passwd"
              readonly
              autocomplete="off"
              spellcheck="false"
              aria-label="新创建的分享提取码"
              @focus="selectOnFocus"
              @click="selectOnFocus"
            />
            <button
              type="button"
              class="btn btn-secondary result-copy"
              data-testid="created-copy-code"
              @click="share.copyCreated('code')"
            >
              <KeyRound :size="14" :stroke-width="1.75" />
              <span>{{ create.copied === 'code' ? '已复制' : '复制提取码' }}</span>
            </button>
          </div>
          <div v-else class="no-code muted-text" data-testid="created-share-no-code">
            此分享无需提取码，任何人持有链接即可访问。
          </div>
        </div>

        <button
          v-if="result.passwd"
          type="button"
          class="btn btn-primary copy-both"
          data-testid="created-copy-both"
          @click="share.copyCreated('both')"
        >
          <Copy :size="15" :stroke-width="1.75" />
          <span>{{ create.copied === 'both' ? '已复制链接及提取码' : '复制链接及提取码' }}</span>
        </button>
        <p v-if="create.error" class="error-text form-error" role="alert" data-testid="create-share-error">
          {{ create.error }}
        </p>
        <p class="form-note muted-text">链接与提取码仅在本次结果中明文展示，请只在可信设备上打开与复制。</p>
      </div>
    </template>

    <template #footer>
      <template v-if="!result">
        <button
          type="button"
          class="btn btn-secondary"
          data-testid="create-share-cancel"
          :disabled="create.submitting"
          @click="share.closeCreate()"
        >
          取消
        </button>
        <button
          type="button"
          class="btn btn-primary"
          data-testid="create-share-submit"
          :disabled="create.submitting"
          :data-loading="create.submitting ? 'true' : undefined"
          @click="share.createShare()"
        >
          <LoaderCircle v-if="create.submitting" :size="15" :stroke-width="1.75" class="spin" />
          <span>{{ create.submitting ? '正在创建…' : '创建分享' }}</span>
        </button>
      </template>
      <button
        v-else
        type="button"
        class="btn btn-primary"
        data-testid="create-share-done"
        data-autofocus
        @click="share.closeCreate()"
      >
        完成
      </button>
    </template>
  </BaseModal>
</template>

<style scoped>
.field-label {
  display: block;
  font-size: var(--text-xs);
  font-weight: 500;
  color: var(--ink-secondary);
  margin-bottom: var(--space-1);
}
.target-list {
  margin-bottom: var(--space-4);
}
.target-items {
  list-style: none;
  margin: 0;
  padding: var(--space-1) var(--space-2);
  background: var(--surface-inset);
  border-radius: var(--radius-sm);
  max-height: 148px;
  overflow-y: auto;
}
.target-item {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-height: 28px;
  font-size: var(--text-sm);
  color: var(--ink);
}
.target-icon {
  flex-shrink: 0;
  color: var(--icon-generic);
}
.target-icon.folder {
  color: var(--icon-folder);
}
.target-name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.target-more {
  padding: var(--space-1) 0;
  font-size: var(--text-xs);
}
.form-field {
  border: 0;
  margin: 0 0 var(--space-4);
  padding: 0;
  min-width: 0;
}
.form-field legend {
  padding: 0;
}
.choice-grid {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}
.choice-card {
  display: flex;
  align-items: flex-start;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-3);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  background: var(--surface);
  cursor: pointer;
}
.choice-card:hover {
  background: var(--surface-hover);
}
.choice-card.selected {
  border-color: var(--accent);
  background: var(--accent-soft);
}
.choice-card input[type='radio'] {
  margin-top: 2px;
  accent-color: var(--accent);
  flex-shrink: 0;
}
.choice-body {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}
.choice-label {
  font-size: var(--text-sm);
  color: var(--ink);
  font-weight: 500;
}
.choice-hint {
  font-size: var(--text-xs);
  color: var(--muted);
  line-height: 1.5;
}
.form-note {
  margin: var(--space-2) 0 0;
  font-size: var(--text-xs);
  line-height: 1.6;
}
.form-error {
  margin: var(--space-2) 0 0;
  font-size: var(--text-sm);
  word-break: break-word;
}
.create-success {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}
.success-head {
  display: flex;
  align-items: flex-start;
  gap: var(--space-2);
}
.success-icon {
  width: 28px;
  height: 28px;
  flex-shrink: 0;
  border-radius: var(--radius-full);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  background: var(--success-bg);
  color: var(--success-ink);
}
.success-title {
  font-size: var(--text-md);
  font-weight: 500;
  color: var(--ink);
}
.success-desc {
  margin-top: 2px;
  line-height: 1.55;
}
.result-field {
  min-width: 0;
}
.result-row {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}
.result-input {
  flex: 1;
  min-width: 0;
  font-family: var(--font-mono);
  font-size: var(--text-xs);
}
.code-input {
  flex: 0 1 180px;
  letter-spacing: 1px;
}
.result-copy {
  flex-shrink: 0;
}
.no-code {
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-sm);
  background: var(--surface-inset);
  font-size: var(--text-sm);
}
.copy-both {
  align-self: flex-start;
}
</style>
