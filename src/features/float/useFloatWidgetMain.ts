import { createFloatMainController } from './floatController';
import { floatDeps } from './floatApi';
import { useSettingsStore } from '../../stores/settings';
import { useUiStore } from '../../stores/ui';

/**
 * 主窗口侧的悬浮窗单例控制器（模块级）：工具栏开关与 App.vue 生命周期共用同一份状态和监听，
 * 避免重复注册 float://state、float://open-main 监听。
 */
export const floatWidgetMain = createFloatMainController({
  invoke: floatDeps.invoke,
  listen: floatDeps.listen,
  openSection(section) {
    if (section === 'settings') {
      useSettingsStore().openDialog();
      return;
    }
    if (section === 'main') return;
    // shares 目前没有独立视图（App.vue 归入 FilesView），仍记录到 ui.activeSection 以保持与侧栏一致。
    useUiStore().setSection(section);
  },
});
