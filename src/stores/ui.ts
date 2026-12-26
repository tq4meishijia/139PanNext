import { computed, reactive } from 'vue';
import type { BatchSummary } from '../utils/fileOps';

export type ThemeMode = 'system' | 'light' | 'dark';
export type DensityMode = 'compact' | 'comfortable' | 'relaxed';
export type ViewMode = 'list' | 'grid';
export type SectionKey = 'files' | 'downloads' | 'uploads' | 'shares' | 'recycle' | 'share-manage';
export type ToastType = 'success' | 'error' | 'warning' | 'info';

export interface ToastItem {
  id: number;
  type: ToastType;
  message: string;
  actionLabel?: string;
  actionKey?: string;
  details?: { path: string; reason: string }[];
  count: number;
}

export interface MenuItemDef {
  id: string;
  label: string;
  icon?: string;
  disabled?: boolean;
  danger?: boolean;
  bold?: boolean;
  dividerBefore?: boolean;
  title?: string;
  header?: boolean;
  onSelect?: () => void;
}

export interface ContextMenuState {
  visible: boolean;
  x: number;
  y: number;
  items: MenuItemDef[];
  returnFocus?: HTMLElement | null;
}

function readStorage(key: string, fallback: string): string {
  try {
    return localStorage.getItem(key) || fallback;
  } catch {
    return fallback;
  }
}

function writeStorage(key: string, val: string): void {
  try {
    localStorage.setItem(key, val);
  } catch {
    // ignore storage quota / privacy mode
  }
}

const state = reactive({
  activeSection: 'files' as SectionKey,
  themeMode: (readStorage('139pannext.theme', 'system') as ThemeMode) || 'system',
  density: (readStorage('139pannext.density', 'comfortable') as DensityMode) || 'comfortable',
  viewMode: 'list' as ViewMode,
  sidebarCollapsed: false,
  toasts: [] as ToastItem[],
  contextMenu: { visible: false, x: 0, y: 0, items: [] as MenuItemDef[] } as ContextMenuState,
});

let toastSeq = 1;
const timers = new Map<number, ReturnType<typeof setTimeout>>();
let mediaQuery: MediaQueryList | null = null;
let mediaBound = false;

function resolveTheme(): 'light' | 'dark' {
  if (state.themeMode === 'dark' || state.themeMode === 'light') return state.themeMode;
  if (typeof window !== 'undefined' && window.matchMedia) {
    return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  }
  return 'light';
}

function applyDom(): void {
  if (typeof document === 'undefined') return;
  document.documentElement.dataset.theme = resolveTheme();
  document.documentElement.dataset.density = state.density;
}

function initTheme(): void {
  applyDom();
  if (!mediaBound && typeof window !== 'undefined' && window.matchMedia) {
    mediaBound = true;
    mediaQuery = window.matchMedia('(prefers-color-scheme: dark)');
    mediaQuery.addEventListener('change', applyDom);
  }
}

function dismissToastImpl(id: number): void {
  const idx = state.toasts.findIndex((t) => t.id === id);
  if (idx >= 0) state.toasts.splice(idx, 1);
  const tm = timers.get(id);
  if (tm) clearTimeout(tm);
  timers.delete(id);
}

function scheduleDismiss(id: number, delay: number): void {
  const prev = timers.get(id);
  if (prev) clearTimeout(prev);
  if (delay <= 0) return;
  timers.set(
    id,
    setTimeout(() => {
      dismissToastImpl(id);
    }, delay),
  );
}

export function useUiStore() {
  const setTheme = (mode: ThemeMode) => {
    state.themeMode = mode;
    writeStorage('139pannext.theme', mode);
    applyDom();
  };

  const setDensity = (mode: DensityMode) => {
    state.density = mode;
    writeStorage('139pannext.density', mode);
    applyDom();
  };

  const setViewMode = (mode: ViewMode) => {
    state.viewMode = mode;
  };

  const setSection = (section: SectionKey) => {
    state.activeSection = section;
    closeContextMenu();
  };

  const toggleSidebar = () => {
    state.sidebarCollapsed = !state.sidebarCollapsed;
  };

  const pushToast = (opts: {
    type: ToastType;
    message: string;
    actionLabel?: string;
    actionKey?: string;
    details?: { path: string; reason: string }[];
  }): number => {
    const existing = state.toasts.find((t) => t.message === opts.message && !opts.details);
    if (existing) {
      existing.count += 1;
      scheduleDismiss(existing.id, opts.type === 'error' ? 6000 : 3500);
      return existing.id;
    }
    const id = toastSeq++;
    state.toasts.push({
      id,
      type: opts.type,
      message: opts.message,
      actionLabel: opts.actionLabel,
      actionKey: opts.actionKey,
      details: opts.details,
      count: 1,
    });
    while (state.toasts.length > 6) {
      const removed = state.toasts.shift();
      if (removed) {
        const tm = timers.get(removed.id);
        if (tm) clearTimeout(tm);
        timers.delete(removed.id);
      }
    }
    scheduleDismiss(id, opts.type === 'error' ? 6000 : 3800);
    return id;
  };

  const pushBatchResult = (summary: BatchSummary, successActionLabel?: string): void => {
    if (summary.allOk) {
      pushToast({ type: 'success', message: summary.title });
    } else {
      pushToast({
        type: 'warning',
        message: summary.title,
        details: summary.details,
        actionLabel: successActionLabel,
        actionKey: successActionLabel ? 'open-settings' : undefined,
      });
    }
  };

  const dismissToast = (id: number) => dismissToastImpl(id);

  const pauseToastTimer = (id: number) => {
    const tm = timers.get(id);
    if (tm) clearTimeout(tm);
  };

  const resumeToastTimer = (id: number) => {
    const t = state.toasts.find((it) => it.id === id);
    if (t) scheduleDismiss(id, t.type === 'error' ? 3000 : 2000);
  };

  const openContextMenu = (x: number, y: number, items: MenuItemDef[], returnFocus?: HTMLElement | null) => {
    state.contextMenu.x = x;
    state.contextMenu.y = y;
    state.contextMenu.items = items;
    state.contextMenu.returnFocus = returnFocus || null;
    state.contextMenu.visible = true;
  };

  function closeContextMenu() {
    state.contextMenu.visible = false;
  }

  return {
    state,
    activeSection: computed(() => state.activeSection),
    canWriteHint: '当前存储域仅支持浏览与下载',
    initTheme,
    setTheme,
    setDensity,
    setViewMode,
    setSection,
    toggleSidebar,
    pushToast,
    pushBatchResult,
    dismissToast,
    pauseToastTimer,
    resumeToastTimer,
    openContextMenu,
    closeContextMenu,
  };
}
