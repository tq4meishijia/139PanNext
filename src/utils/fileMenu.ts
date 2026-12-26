import type { FileItem } from '../types/api';
import type { MenuItemDef } from '../stores/ui';
import { useFilesStore } from '../stores/files';
import { useFavoritesStore } from '../stores/favorites';
import { useUiStore } from '../stores/ui';
import { useShareManageStore } from '../stores/shareManage';
import { pickUploadFiles } from '../api/client';
import { usePreviewStore } from '../stores/preview';

export function effectiveSelection(item: FileItem): FileItem[] {
  const files = useFilesStore();
  const pool = files.isShareView.value ? files.state.share.items : files.state.items;
  if (files.state.selectedIds.includes(item.id)) {
    const chosen = pool.filter((it) => files.state.selectedIds.includes(it.id));
    if (chosen.length) return chosen;
  }
  files.state.selectedIds = [item.id];
  files.state.anchorId = item.id;
  return [item];
}

export function runItemAction(action: string, item: FileItem): void {
  const files = useFilesStore();
  const ui = useUiStore();
  if (action === 'open') {
    if (!item.isDir) {
      usePreviewStore().open(item, files.isShareView.value ? 'share' : files.state.domain);
      return;
    }
    void files.openItem(item);
    return;
  }
  if (action === 'preview') {
    if (!item.isDir) usePreviewStore().open(item, files.isShareView.value ? 'share' : files.state.domain);
    return;
  }
  if (action === 'toggle-favorite' || action === 'edit-tags') {
    if (files.isShareView.value) {
      ui.pushToast({ type: 'info', message: '分享浏览视图不支持本机收藏与标签' });
      return;
    }
    const favorites = useFavoritesStore();
    const chosen = effectiveSelection(item);
    if (action === 'toggle-favorite') {
      void favorites.toggleStarMany(chosen).then((ok) => {
        if (!ok) ui.pushToast({ type: 'error', message: favorites.state.error || '收藏操作失败' });
      });
    } else {
      favorites.openTagDialog(chosen);
    }
    return;
  }
  const targets = effectiveSelection(item);
  const filesOnly = targets.filter((t) => !t.isDir);
  const dirs = targets.filter((t) => t.isDir);
  switch (action) {
    case 'download':
      if (files.isShareView.value) {
        // 分享链接只支持逐文件取直链，不支持文件夹打包
        if (dirs.length) ui.pushToast({ type: 'info', message: '分享内容暂不支持打包下载，请进入文件夹后选择文件下载' });
        if (filesOnly.length) void files.downloadShareSelected(filesOnly);
      } else if (targets.length === 1 && !item.isDir) {
        // 单文件：保持原有“直接加入下载队列”的行为
        void files.downloadFiles(filesOnly);
      } else if (dirs.length) {
        // 文件夹 / 多选含文件夹：先确认保存目录，再交给服务端打包为 ZIP
        if (files.state.domain !== 'personal_new') {
          ui.pushToast({
            type: 'error',
            message: `文件夹打包下载仅支持个人云新版（personal_new），当前存储域为「${files.domainLabel.value}」`,
          });
        } else if (files.archiveActive.value) {
          ui.pushToast({ type: 'info', message: '已有文件夹正在打包生成 ZIP，请等待完成或先取消当前打包' });
        } else {
          files.state.downloadConfirmItems = targets;
          files.state.downloadConfirmOpen = true;
        }
      } else if (!filesOnly.length) {
        ui.pushToast({ type: 'info', message: '文件夹请进入后选择文件下载' });
      } else {
        files.state.downloadConfirmItems = filesOnly;
        files.state.downloadConfirmOpen = true;
      }
      break;
    case 'download-custom':
      files.state.downloadConfirmItems = targets;
      files.state.downloadConfirmOpen = true;
      break;
    case 'direct-link':
      void files.showDirectLink(item);
      break;
    case 'share': {
      if (!files.canWrite.value) {
        ui.pushToast({ type: 'info', message: '仅个人云新版中的文件或文件夹可以创建分享' });
        return;
      }
      useShareManageStore().openCreate(
        targets.map((t) => ({ id: t.id, name: t.name, isDir: t.isDir })),
      );
      break;
    }
    case 'rename':
      if (!files.canWrite.value) {
        ui.pushToast({ type: 'info', message: '当前存储域仅支持浏览与下载' });
        return;
      }
      if (targets.length > 1) {
        ui.pushToast({ type: 'info', message: '请只选择一个项目进行重命名' });
        return;
      }
      files.state.renamingId = item.id;
      break;
    case 'move':
      files.state.moveCopyMode = 'move';
      break;
    case 'copy':
      files.state.moveCopyMode = 'copy';
      break;
    case 'delete':
      if (!files.canWrite.value) {
        ui.pushToast({ type: 'info', message: '当前存储域仅支持浏览与下载' });
        return;
      }
      files.state.deleteItems = targets;
      files.state.deleteOpen = true;
      break;
  }
}

export function buildItemMenu(item: FileItem): MenuItemDef[] {
  const files = useFilesStore();
  const favorites = useFavoritesStore();
  const targets = effectiveSelection(item);
  const multi = targets.length > 1;
  const canWrite = files.canWrite.value;
  const isShareView = files.isShareView.value;
  const allFav = targets.length > 0 && targets.every((t) => favorites.isFavorite(t.id));
  const roTitle = '该写操作目前仅支持个人云新版（personal_new）';
  const hasDir = targets.some((t) => t.isDir);
  const shareDirs = files.isShareView.value && hasDir;
  const domainBlocked = hasDir && !files.isShareView.value && files.state.domain !== 'personal_new';
  const zipBusy = hasDir && files.archiveActive.value;
  const downloadLabel = hasDir
    ? multi ? `打包下载（${targets.length} 项，ZIP）` : '打包下载（ZIP）'
    : multi ? `下载（${targets.length} 项）` : '下载';
  const downloadTitle = shareDirs
    ? '分享内容暂不支持打包下载，请进入文件夹后选择文件下载'
    : domainBlocked
      ? '文件夹打包下载仅支持个人云新版（personal_new）'
      : zipBusy
        ? '已有文件夹正在打包生成 ZIP，请稍候'
        : hasDir
          ? '由 139 服务端打包为 ZIP，完成后自动加入 aria2 下载队列'
          : undefined;
  const items: MenuItemDef[] = [];

  if (multi) items.push({ id: 'header-sel', label: `已选 ${targets.length} 项`, header: true });

  if (!multi) {
    if (item.isDir) {
      items.push({
        id: 'open',
        label: '打开',
        bold: true,
        onSelect: () => runItemAction('open', item),
      });
    } else {
      items.push({
        id: 'preview',
        label: '预览',
        bold: true,
        onSelect: () => runItemAction('preview', item),
      });
    }
  }

  items.push({
    id: 'download',
    label: downloadLabel,
    disabled: zipBusy,
    title: downloadTitle,
    onSelect: () => runItemAction('download', item),
  });

  if (!multi && !item.isDir) {
    items.push({
      id: 'direct-link',
      label: '复制下载直链',
      onSelect: () => runItemAction('direct-link', item),
    });
  }

  // F13：本机收藏 / 本机标签（仅保存在此设备，不跨设备同步，不写回云盘）
  items.push({
    id: 'toggle-favorite',
    label: multi
      ? allFav
        ? `取消本机收藏（${targets.length} 项）`
        : `加入本机收藏（${targets.length} 项）`
      : allFav
        ? '取消本机收藏'
        : '加入本机收藏',
    dividerBefore: true,
    disabled: isShareView,
    title: isShareView ? '分享浏览视图不支持本机收藏与标签' : '仅保存在此设备，不跨设备同步，也不写回云盘',
    onSelect: () => runItemAction('toggle-favorite', item),
  });
  items.push({
    id: 'edit-tags',
    label: multi ? `本机标签…（已选 ${targets.length} 项）` : '本机标签…',
    disabled: isShareView,
    title: isShareView ? '分享浏览视图不支持本机收藏与标签' : '本机标签仅保存在此设备，不跨设备同步，也不写回云盘',
    onSelect: () => runItemAction('edit-tags', item),
  });
  items.push({
    id: 'share',
    label: multi ? `分享（${targets.length} 项）` : '分享',
    disabled: !canWrite,
    title: canWrite ? '创建分享链接' : roTitle,
    onSelect: () => runItemAction('share', item),
  });

  if (multi) {
    items.push({
      id: 'rename',
      label: '重命名（请单选后重命名）',
      disabled: true,
      title: canWrite ? '请单选后重命名' : roTitle,
    });
  } else {
    items.push({
      id: 'rename',
      label: '重命名 (F2)',
      disabled: !canWrite,
      title: canWrite ? '重命名' : roTitle,
      onSelect: () => runItemAction('rename', item),
    });
  }

  items.push(
    {
      id: 'move',
      label: '移动到…',
      disabled: !canWrite,
      title: canWrite ? '移动到目标目录' : roTitle,
      onSelect: () => runItemAction('move', item),
    },
    {
      id: 'copy',
      label: '复制到…',
      disabled: !canWrite,
      title: canWrite ? '复制到目标目录' : roTitle,
      onSelect: () => runItemAction('copy', item),
    },
    {
      id: 'delete',
      label: multi ? `移入回收站（${targets.length} 项）` : '移入回收站',
      danger: true,
      dividerBefore: true,
      disabled: !canWrite,
      title: canWrite ? '移入回收站，可在云盘回收站恢复' : roTitle,
      onSelect: () => runItemAction('delete', item),
    },
  );
  return items;
}

export function buildBlankMenu(): MenuItemDef[] {
  const files = useFilesStore();
  const ui = useUiStore();
  const canWrite = files.canWrite.value;
  const roTitle = '当前存储域仅支持浏览与下载';
  return [
    {
      id: 'mkdir',
      label: '新建文件夹',
      disabled: !canWrite,
      title: canWrite ? '新建文件夹' : roTitle,
      onSelect: () => files.openMkdir(),
    },
    {
      id: 'upload-file',
      label: '上传文件',
      disabled: !canWrite,
      title: canWrite ? '上传文件到当前目录' : roTitle,
      onSelect: () => {
        void pickUploadFiles()
          .then((paths) => (paths.length ? files.enqueueUploadPaths(paths) : undefined))
          .catch(() => ui.pushToast({ type: 'error', message: '无法打开文件选择器' }));
      },
    },
    {
      id: 'refresh',
      label: '刷新',
      dividerBefore: true,
      onSelect: () => void files.refresh(),
    },
    {
      id: 'select-all',
      label: '全选',
      onSelect: () => files.setSelectAll(true),
    },
    {
      id: 'toggle-view',
      label: ui.state.viewMode === 'list' ? '视图切换：网格' : '视图切换：列表',
      onSelect: () => ui.setViewMode(ui.state.viewMode === 'list' ? 'grid' : 'list'),
    },
  ];
}
