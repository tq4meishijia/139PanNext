<script setup lang="ts">
import { computed } from 'vue';
import {
  ArrowUpFromLine,
  CloudAlert,
  FolderOpen,
  Link2Off,
  Lock,
  SearchX,
  ShieldAlert,
  UserRound,
} from '@lucide/vue';

const props = defineProps<{
  kind: 'unauth' | 'empty' | 'empty-download' | 'empty-upload' | 'search-empty' | 'error' | 'expired' | 'forbidden' | 'share-error' | 'share-empty';
  title?: string;
  description?: string;
  primaryText?: string;
  secondaryText?: string;
  keyword?: string;
  totalCount?: number;
}>();

const emit = defineEmits<{ primary: []; secondary: [] }>();

const meta = computed(() => {
  switch (props.kind) {
    case 'unauth':
      return {
        icon: UserRound,
        title: '登录后查看你的云盘文件',
        desc: '使用中国移动云盘官方登录态，凭据经 DPAPI 加密保存在本机',
        primary: '立即登录',
      };
    case 'empty-download':
      return {
        icon: ArrowUpFromLine,
        title: '暂无下载任务',
        desc: '添加云盘文件或粘贴 HTTP/HTTPS 链接，由内建 aria2 引擎高速下载',
        primary: '添加链接任务',
      };
    case 'empty-upload':
      return {
        icon: ArrowUpFromLine,
        title: '暂无上传任务',
        desc: '从我的文件拖拽文件进来，或点击右上角「上传文件」开始上传',
        primary: '上传文件',
      };
    case 'search-empty':
      return {
        icon: SearchX,
        title: `没有找到匹配「${props.keyword || ''}」的文件`,
        desc: `试试缩短关键词，或清空搜索查看全部 ${props.totalCount ?? 0} 项`,
        primary: '清空搜索',
      };
    case 'error':
      return { icon: CloudAlert, title: '文件列表加载失败', desc: '网络或云端服务异常，请稍后重试', primary: '重新加载' };
    case 'expired':
      return {
        icon: ShieldAlert,
        title: '登录状态已过期',
        desc: '你的登录凭据已失效，重新登录后即可继续，已下载到一半的任务可在传输列表重试',
        primary: '重新登录',
      };
    case 'forbidden':
      return {
        icon: Lock,
        title: '你没有访问此目录的权限',
        desc: '当前账号无权查看该共享群/家庭云目录，可切换其他目录或联系所有者授权',
        primary: '返回上一级',
      };
    case 'share-error':
      return {
        icon: Link2Off,
        title: '分享链接无法打开',
        desc: '该分享可能已被取消、链接已过期、提取码错误，或 link_id 不正确',
        primary: '重新输入',
      };
    case 'share-empty':
      return {
        icon: FolderOpen,
        title: '这个分享文件夹里没有文件',
        desc: '分享内容为空，可返回上级目录查看',
        primary: '',
      };
    default:
      return {
        icon: FolderOpen,
        title: '这个文件夹还是空的',
        desc: '拖拽文件到这里上传，或点击右上角「上传」开始',
        primary: '上传文件',
      };
  }
});
</script>

<template>
  <div class="state-placeholder">
    <component :is="meta.icon" :size="32" :stroke-width="1.75" class="state-icon" />
    <h3 class="state-title">{{ title || meta.title }}</h3>
    <p class="state-desc">{{ description || meta.desc }}</p>
    <div class="state-actions">
      <button
        v-if="(primaryText !== undefined ? primaryText : meta.primary)"
        type="button"
        class="btn btn-primary"
        @click="emit('primary')"
      >
        {{ primaryText !== undefined ? primaryText : meta.primary }}
      </button>
      <button
        v-if="secondaryText"
        type="button"
        class="btn btn-secondary"
        @click="emit('secondary')"
      >
        {{ secondaryText }}
      </button>
    </div>
  </div>
</template>

<style scoped>
.state-placeholder {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  text-align: center;
  padding: var(--space-12) var(--space-6);
  min-height: 260px;
  gap: var(--space-2);
}
.state-icon {
  color: var(--muted);
  margin-bottom: var(--space-2);
}
.state-title {
  margin: 0;
  font-size: var(--text-lg);
  font-weight: 500;
  color: var(--ink);
}
.state-desc {
  margin: 0;
  font-size: var(--text-sm);
  color: var(--muted);
  max-width: 52ch;
  line-height: var(--leading-body);
}
.state-actions {
  display: flex;
  gap: var(--space-2);
  margin-top: var(--space-3);
}
</style>
