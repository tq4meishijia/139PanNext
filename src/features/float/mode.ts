/** 前端运行模式：主工作台（App.vue）或桌面悬浮窗（FloatApp.vue）。 */
export type AppMode = 'main' | 'float';

/**
 * 解析本次页面加载应挂载的根组件。
 * - 后端悬浮窗加载 `index.html?mode=float`（见 src-tauri/src/features/float_window.rs）。
 * - 路径 `/float`、`/float.html`（或任意以 `/float` 结尾的路径）用于纯浏览器预览/测试。
 * - 其余一律主工作台，保证主窗口行为不变。
 */
export function resolveAppMode(search: string, pathname = '/'): AppMode {
  const raw = (search || '').trim();
  let params: URLSearchParams;
  try {
    params = new URLSearchParams(raw.startsWith('?') ? raw.slice(1) : raw);
  } catch {
    params = new URLSearchParams();
  }
  const mode = (params.get('mode') || '').trim().toLowerCase();
  if (mode === 'float') return 'float';

  const path = (pathname || '/').replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase() || '/';
  if (path === '/float' || path.endsWith('/float') || path === '/float.html' || path.endsWith('/float.html')) {
    return 'float';
  }
  return 'main';
}
