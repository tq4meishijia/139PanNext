<script setup lang="ts">
import { computed } from 'vue';
import {
  File,
  FileArchive,
  FileImage,
  FileMusic,
  FileSpreadsheet,
  FileText,
  FileVideo,
  Folder,
} from '@lucide/vue';

const props = withDefaults(
  defineProps<{ name: string; isDir: boolean; size?: number }>(),
  { size: 16 },
);

const meta = computed(() => {
  if (props.isDir) return { icon: Folder, color: 'var(--icon-folder)' };
  const ext = (props.name.split('.').pop() || '').toLowerCase();
  if (['jpg', 'jpeg', 'png', 'gif', 'webp', 'bmp', 'heic', 'svg', 'ico'].includes(ext)) {
    return { icon: FileImage, color: 'var(--icon-image)' };
  }
  if (['mp4', 'mkv', 'avi', 'mov', 'wmv', 'flv', 'webm', 'm4v', 'ts'].includes(ext)) {
    return { icon: FileVideo, color: 'var(--icon-video)' };
  }
  if (['mp3', 'flac', 'wav', 'aac', 'm4a', 'ogg', 'wma', 'ape'].includes(ext)) {
    return { icon: FileMusic, color: 'var(--icon-audio)' };
  }
  if (['zip', 'rar', '7z', 'tar', 'gz', 'bz2', 'xz', 'iso', 'cab', 'zst'].includes(ext)) {
    return { icon: FileArchive, color: 'var(--icon-archive)' };
  }
  if (['xls', 'xlsx', 'csv', 'et', 'ods'].includes(ext)) {
    return { icon: FileSpreadsheet, color: 'var(--icon-sheet)' };
  }
  if (['pdf', 'doc', 'docx', 'txt', 'md', 'ppt', 'pptx', 'wps'].includes(ext)) {
    return { icon: FileText, color: 'var(--icon-doc)' };
  }
  return { icon: File, color: 'var(--icon-generic)' };
});
</script>

<template>
  <component
    :is="meta.icon"
    :size="size"
    :stroke-width="1.75"
    :style="{ color: meta.color, flexShrink: 0 }"
  />
</template>
