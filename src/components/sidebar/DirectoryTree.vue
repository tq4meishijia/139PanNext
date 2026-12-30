<script setup lang="ts">
import { computed } from 'vue';
import { ChevronRight, Folder, FolderOpen, LoaderCircle } from '@lucide/vue';
import { useFilesStore } from '../../stores/files';
import { joinRemotePath } from '../../utils/fileOps';

interface FlatNode {
  key: string;
  name: string;
  path: string;
  folderId?: string;
  depth: number;
  hasLoadedChildren: boolean;
}

const files = useFilesStore();

const flatNodes = computed<FlatNode[]>(() => {
  const out: FlatNode[] = [];
  out.push({ key: 'root', name: '根目录', path: '/', folderId: files.state.crumbs[0]?.folderId, depth: 0, hasLoadedChildren: Boolean(files.state.treeCache.root) });
  const walk = (parentKey: string, parentPath: string, depth: number) => {
    const children = files.state.treeCache[parentKey] || [];
    for (const item of children) {
      if (!item.isDir) continue;
      const fullPath = joinRemotePath(parentPath, item.name);
      const key = files.treeNodeKey(item, fullPath);
      out.push({
        key,
        name: item.name,
        path: fullPath,
        folderId: item.id,
        depth,
        hasLoadedChildren: Boolean(files.state.treeCache[key]),
      });
      if (files.state.treeExpanded.includes(key)) {
        walk(key, fullPath, depth + 1);
      }
    }
  };
  if (files.state.treeExpanded.includes('root')) walk('root', '/', 1);
  return out;
});

function isExpanded(key: string) {
  return files.state.treeExpanded.includes(key);
}

function isCurrent(node: FlatNode) {
  if (node.path === '/') return files.currentPath.value === '/' || files.state.crumbs.length <= 1;
  return files.currentPath.value === node.path || files.currentPath.value.startsWith(node.path + '/');
}

function isExact(node: FlatNode) {
  return node.path === files.currentPath.value || (node.path === '/' && files.currentPath.value === '/');
}

function onRowKeydown(e: KeyboardEvent, idx: number) {
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    e.preventDefault();
    const rows = (e.currentTarget as HTMLElement)?.closest('.tree-root')?.querySelectorAll<HTMLElement>('[data-testid="tree-node"]');
    if (!rows) return;
    const next = e.key === 'ArrowDown' ? Math.min(rows.length - 1, idx + 1) : Math.max(0, idx - 1);
    rows[next]?.focus();
  }
}
</script>

<template>
  <div class="tree-root" role="tree" aria-label="目录树">
    <template v-for="(node, idx) in flatNodes" :key="node.key">
      <div
        class="tree-row"
        :class="{ 'tree-selected': isExact(node), 'tree-ancestor': isCurrent(node) && !isExact(node) }"
        data-testid="tree-node"
        :data-path="node.path"
        role="treeitem"
        :aria-expanded="isExpanded(node.key)"
        :aria-selected="isExact(node)"
        :tabindex="idx === 0 ? 0 : -1"
        :style="{ paddingLeft: `${8 + node.depth * 14}px` }"
        :title="node.path"
        @keydown="onRowKeydown($event, idx)"
      >
        <button
          type="button"
          class="tree-chevron"
          :aria-label="isExpanded(node.key) ? `收起 ${node.name}` : `展开 ${node.name}`"
          @click.stop="files.toggleTreeNode(node.key, node.path, node.folderId)"
        >
          <ChevronRight
            :size="16"
            :stroke-width="1.75"
            class="chev-icon"
            :class="{ 'chev-open': isExpanded(node.key) }"
          />
        </button>
        <button
          type="button"
          class="tree-label-btn"
          @click.stop="files.selectTreePath(node.path, node.name)"
          @dblclick.stop="files.toggleTreeNode(node.key, node.path, node.folderId)"
        >
          <FolderOpen v-if="isExpanded(node.key)" :size="16" :stroke-width="1.75" class="folder-icon" />
          <Folder v-else :size="16" :stroke-width="1.75" class="folder-icon" />
          <span class="tree-name">{{ node.name }}</span>
        </button>
        <LoaderCircle
          v-if="files.state.treeLoading.includes(node.key)"
          :size="16"
          :stroke-width="1.75"
          class="spin tree-loading"
        />
      </div>
      <button
        v-if="files.state.treeErrors.includes(node.key)"
        type="button"
        class="tree-error"
        @click="files.loadTreeChildren(node.key, node.path, node.folderId, true)"
      >
        加载失败，点击重试
      </button>
    </template>
  </div>
</template>

<style scoped>
.tree-root {
  padding: var(--space-1) var(--space-2);
  outline: none;
}
.tree-row {
  position: relative;
  height: 30px;
  display: flex;
  align-items: center;
  border-radius: var(--radius-sm);
  color: var(--ink-secondary);
  gap: 2px;
}
.tree-row:hover {
  background: var(--surface-hover);
}
.tree-selected {
  background: var(--surface);
  color: var(--accent-ink);
  font-weight: 500;
  box-shadow: var(--shadow-card);
}
.tree-selected::before {
  content: '';
  position: absolute;
  left: 0;
  top: 8px;
  bottom: 8px;
  width: 3px;
  border-radius: var(--radius-full);
  background: var(--accent);
}
.tree-ancestor {
  color: var(--ink);
}
.tree-ancestor .tree-name {
  font-weight: 500;
}
.tree-chevron {
  width: 20px;
  height: 24px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  color: var(--muted);
}
.chev-icon {
  transition: transform var(--dur-base) var(--ease-out);
}
.chev-open {
  transform: rotate(90deg);
}
.tree-label-btn {
  flex: 1;
  min-width: 0;
  height: 100%;
  display: flex;
  align-items: center;
  gap: var(--space-1);
  text-align: left;
  color: inherit;
  font-size: var(--text-sm);
}
.folder-icon {
  color: var(--icon-folder);
  flex-shrink: 0;
}
.tree-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.tree-loading {
  color: var(--accent-ink);
  margin-right: var(--space-1);
}
.tree-error {
  font-size: var(--text-xs);
  color: var(--danger-ink);
  padding: var(--space-1) var(--space-2);
  text-align: left;
}
</style>
