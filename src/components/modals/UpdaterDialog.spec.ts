import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createSSRApp } from 'vue';
import { renderToString } from '@vue/server-renderer';
import type { UpdateSnapshot } from '../../types/api';

vi.mock('./BaseModal.vue', async () => {
  const { defineComponent, h } = await import('vue');
  return {
    default: defineComponent({
      name: 'BaseModalStub',
      props: {
        open: Boolean,
        title: String,
        width: Number,
        closeDisabled: Boolean,
      },
      setup(props, { slots }) {
        return () =>
          props.open
            ? h('section', { class: 'modal-stub', 'data-title': props.title }, [
                h('h2', props.title),
                slots.default?.(),
                h('footer', slots.footer?.()),
              ])
            : null;
      },
    }),
  };
});
vi.mock('../../api/client', () => ({
  invokeCmd: vi.fn(),
  listenSafe: vi.fn(async () => () => {}),
}));
vi.mock('../../api/updater', () => ({
  updaterApi: {
    getStatus: vi.fn(),
    getActivity: vi.fn(),
    check: vi.fn(),
    download: vi.fn(),
    install: vi.fn(),
    restart: vi.fn(),
  },
}));
vi.mock('../../api/transfers', () => ({
  transfersApi: { pauseTransfer: vi.fn() },
}));
vi.mock('../../api/downloads', () => ({
  downloadsApi: { pauseDownload: vi.fn() },
}));

import UpdaterDialog from './UpdaterDialog.vue';
import { useUpdaterStore } from '../../stores/updater';

const { state } = useUpdaterStore();

function snapshot(patch: Partial<UpdateSnapshot> = {}): UpdateSnapshot {
  return {
    currentVersion: '0.2.0',
    configured: true,
    phase: 'idle',
    update: null,
    progress: null,
    error: null,
    canCancel: false,
    ...patch,
  };
}

const info = {
  currentVersion: '0.2.0',
  version: '0.3.0',
  notes: '新增离线更新说明。\n修复若干问题。',
  publishedAt: '2026-12-20T10:00:00Z',
};

function activeActivity() {
  return {
    uploadIds: ['u1', 'u2'],
    downloadIds: ['d1'],
    uploads: 2,
    downloads: 1,
    total: 3,
  };
}

function noActivity() {
  return { uploadIds: [], downloadIds: [], uploads: 0, downloads: 0, total: 0 };
}

function setState(patch: Partial<typeof state> = {}): void {
  state.dialogOpen = true;
  state.snapshot = snapshot();
  state.statusLoading = false;
  state.statusError = null;
  state.notice = null;
  state.checkPending = false;
  state.downloadPending = false;
  state.installPending = false;
  state.pausingTasks = false;
  state.activityLoading = false;
  state.restartPending = false;
  state.confirmOpen = false;
  state.confirmPurpose = 'install';
  state.activity = null;
  Object.assign(state, patch);
}

async function render(): Promise<string> {
  return renderToString(createSSRApp(UpdaterDialog));
}

beforeEach(() => {
  vi.clearAllMocks();
  setState();
});

describe('UpdaterDialog 真实状态面板', () => {
  it('idle 展示当前版本与主动检查入口，不含假进度/假成功', async () => {
    const html = await render();
    expect(html).toContain('v0.2.0');
    expect(html).toContain('仅在你主动操作时检查');
    expect(html).toContain('data-testid="update-check-button"');
    expect(html).toContain('检查更新');
    expect(html).not.toContain('下载更新');
    expect(html).not.toContain('role="progressbar"');
    expect(html).not.toContain('已是最新版本');
  });

  it('statusError 提示无法读取状态而不是把版本判为最新', async () => {
    setState({
      statusError: { code: 'ERR_NETWORK', message: '更新状态通道不可用', stage: 'status' },
    });
    const html = await render();
    expect(html).toContain('暂时无法获取更新状态');
    expect(html).toContain('更新状态通道不可用');
    expect(html).not.toContain('已是最新版本');
    expect(html).not.toContain('data-testid="update-check-button"');
  });

  it('未配置模式明确说明不会联网/绕过签名，只提供关闭', async () => {
    setState({
      snapshot: snapshot({
        configured: false,
        phase: 'notConfigured',
        error: { code: 'ERR_UPDATE_NOT_CONFIGURED', message: '更新服务未配置', stage: 'config' },
      }),
    });
    const html = await render();
    expect(html).toContain('data-testid="update-not-configured"');
    expect(html).toContain('更新服务未配置');
    expect(html).toContain('HTTPS 更新清单与签名公钥');
    expect(html).toContain('不会检查、下载或安装更新');
    expect(html).not.toContain('data-testid="update-check-button"');
    expect(html).not.toContain('data-testid="update-retry-button"');
  });

  it('非法配置显示可读原因，不出现检查按钮', async () => {
    setState({
      snapshot: snapshot({
        configured: false,
        phase: 'notConfigured',
        error: {
          code: 'ERR_UPDATE_CONFIG_INVALID',
          message: '更新地址必须使用 HTTPS',
          stage: 'config',
        },
      }),
    });
    const html = await render();
    expect(html).toContain('更新配置无效');
    expect(html).toContain('更新地址必须使用 HTTPS');
    expect(html).not.toContain('data-testid="update-check-button"');
  });

  it('checking 显示检查中动效文本且不可重复点击', async () => {
    setState({ snapshot: snapshot({ phase: 'checking' }) });
    const html = await render();
    expect(html).toContain('data-testid="update-checking"');
    expect(html).toContain('正在检查更新');
    expect(html).toMatch(/class="btn btn-primary" disabled[^>]*><span class="spinner tiny light"/u);
    expect(html).toContain('</span>检查中…');
  });

  it('upToDate 显示已是最新并可再次检查', async () => {
    setState({ snapshot: snapshot({ phase: 'upToDate' }) });
    const html = await render();
    expect(html).toContain('data-testid="update-up-to-date"');
    expect(html).toContain('已是最新版本');
    expect(html).toContain('v0.2.0 已是可用版本');
    expect(html).toContain('再次检查');
  });

  it('available 显示新版本、发布日期、纯文本说明与下载按钮', async () => {
    setState({
      snapshot: snapshot({
        phase: 'available',
        update: { ...info, notes: '首行说明\n第二行 <b>不应成为标签</b> & "引号"' },
      }),
    });
    const html = await render();
    expect(html).toContain('v0.3.0');
    expect(html).toContain('data-testid="update-new-version"');
    expect(html).toContain('data-testid="update-notes"');
    expect(html).toContain('首行说明\n第二行 &lt;b&gt;不应成为标签&lt;/b&gt; &amp; &quot;引号&quot;');
    expect(html).not.toContain('<b>不应成为标签</b>');
    expect(html).toContain('下载完成后会校验安装包签名');
    expect(html).toContain('data-testid="update-download-button"');
    expect(html).toContain('稍后');
  });

  it('available 对恶意 HTML/脚本说明只做转义显示', async () => {
    const payload = '<img src=x onerror="alert(1)"><script>window.pwned=1</script><iframe src="https://evil.invalid">';
    setState({
      snapshot: snapshot({ phase: 'available', update: { ...info, notes: payload } }),
    });
    const html = await render();
    expect(html).not.toContain('<img src=x');
    expect(html).not.toContain('<script>window.pwned');
    expect(html).not.toContain('<iframe');
    expect(html).toContain('&lt;img src=x onerror=&quot;alert(1)&quot;&gt;&lt;script&gt;');
  });

  it('缺少 notes 时明确显示未提供说明，不编造更新日志', async () => {
    setState({
      snapshot: snapshot({ phase: 'available', update: { ...info, notes: null, publishedAt: null } }),
    });
    const html = await render();
    expect(html).toContain('本次更新未提供版本说明');
    expect(html).not.toContain('data-testid="update-notes"');
  });

  it('downloading 已知总量：按真实字节/百分比显示进度条且无取消按钮', async () => {
    setState({
      snapshot: snapshot({
        phase: 'downloading',
        update: info,
        progress: { downloadedBytes: 1536, totalBytes: 4096, percent: 37.5 },
      }),
    });
    const html = await render();
    expect(html).toContain('data-testid="update-downloading"');
    expect(html).toContain('role="progressbar"');
    expect(html).toContain('aria-valuenow="37.5"');
    expect(html).toContain('style="width:37.5%;"');
    expect(html).toContain('1.5 KB / 4.0 KB');
    expect(html).toContain('38%');
    expect(html).not.toContain('is-indeterminate');
    expect(html).not.toContain('取消下载');
    expect(html).toContain('当前不支持取消正在进行的下载');
    expect(html).not.toContain('data-testid="update-download-button"');
  });

  it('downloading 总量未知：显示真实已下载字节与不确定进度，不伪造百分比', async () => {
    setState({
      snapshot: snapshot({
        phase: 'downloading',
        update: info,
        progress: { downloadedBytes: 4096, totalBytes: null, percent: null },
      }),
    });
    const html = await render();
    expect(html).toContain('is-indeterminate');
    expect(html).toContain('已下载 4.0 KB · 服务器未提供总大小');
    expect(html).not.toContain('aria-valuenow=');
    expect(html).toMatch(/class="progress-fill is-indeterminate"/);
  });

  it('downloading 零字节没有百分比，显示正在连接/准备下载', async () => {
    setState({
      snapshot: snapshot({
        phase: 'downloading',
        update: info,
        progress: { downloadedBytes: 0, totalBytes: null, percent: null },
      }),
    });
    const html = await render();
    expect(html).toContain('正在连接并准备下载安装包');
    expect(html).not.toContain('aria-valuenow=');
  });

  it('readyToInstall 仅在真下载完成的快照上出现，提供显式安装入口', async () => {
    setState({ snapshot: snapshot({ phase: 'readyToInstall', update: info }) });
    const html = await render();
    expect(html).toContain('data-testid="update-ready"');
    expect(html).toContain('更新已下载并通过签名校验');
    expect(html).toContain('data-testid="update-install-button"');
    expect(html).toContain('安装更新');
    expect(html).toContain('稍后安装');
    expect(html).not.toContain('role="progressbar"');
    expect(html).not.toContain('立即重启');
  });

  it('installing 等待真实安装器启动结果，不显示安装成功或重启', async () => {
    setState({ snapshot: snapshot({ phase: 'installing', update: info }) });
    const html = await render();
    expect(html).toContain('data-testid="update-installing"');
    expect(html).toContain('正在启动安装程序');
    expect(html).toContain('当前版本会保留');
    expect(html).not.toContain('data-testid="update-restart-button"');
    expect(html).not.toContain('更新已安装，待重启');
    expect(html).not.toContain('data-testid="update-install-button"');
  });

  it('installedPendingRestart 提示新版本需重启才生效，提供稍后/立即重启', async () => {
    setState({ snapshot: snapshot({ phase: 'installedPendingRestart', update: info }) });
    const html = await render();
    expect(html).toContain('data-testid="update-pending-restart"');
    expect(html).toContain('更新已安装，待重启');
    expect(html).toContain('v0.2.0');
    expect(html).toContain('v0.3.0');
    expect(html).toContain('稍后重启');
    expect(html).toContain('data-testid="update-restart-button"');
    expect(html).toContain('立即重启');
  });

  it('下载失败保留旧版本、显示错误代码并可重试下载/重新检查', async () => {
    setState({
      snapshot: snapshot({
        phase: 'failed',
        update: info,
        error: { code: 'ERR_UPDATE_NETWORK', message: '下载服务器连接中断', stage: 'download' },
      }),
    });
    const html = await render();
    expect(html).toContain('data-testid="update-failed"');
    expect(html).toContain('下载更新失败');
    expect(html).toContain('下载服务器连接中断');
    expect(html).toContain('当前版本保持不变');
    expect(html).toContain('ERR_UPDATE_NETWORK');
    expect(html).toContain('重试下载');
    expect(html).toContain('重新检查');
    expect(html).not.toContain('data-testid="update-restart-button"');
  });

  it('安装失败保留旧版本并提供重试安装，不提供直接重启假入口', async () => {
    setState({
      snapshot: snapshot({
        phase: 'failed',
        update: info,
        error: { code: 'ERR_UPDATE_INSTALL_FAILED', message: '安装程序启动失败', stage: 'install' },
      }),
    });
    const html = await render();
    expect(html).toContain('安装更新失败');
    expect(html).toContain('安装程序启动失败');
    expect(html).toContain('data-testid="update-retry-button"');
    expect(html).toContain('重试安装');
    expect(html).not.toContain('重试下载');
    expect(html).not.toContain('data-testid="update-restart-button"');
  });

  it('检查失败可重试检查；notice 不清掉已有可安装状态', async () => {
    setState({
      snapshot: snapshot({
        phase: 'failed',
        error: { code: 'ERR_UPDATE_CHECK_FAILED', message: '清单解析失败', stage: 'check' },
      }),
    });
    let html = await render();
    expect(html).toContain('检查更新失败');
    expect(html).toContain('重试检查');
    setState({
      snapshot: snapshot({ phase: 'readyToInstall', update: info }),
      notice: { code: 'ERR_UPDATE_BUSY', message: '另一个更新操作正在进行', stage: 'install' },
    });
    html = await render();
    expect(html).toContain('data-testid="update-notice"');
    expect(html).toContain('另一个更新操作正在进行');
    expect(html).toContain('data-testid="update-install-button"');
  });
});

describe('UpdaterDialog 安装二次确认与活动任务提醒', () => {
  it('有上传/下载任务时显示真实数量、三种决策（稍后/仍然继续/暂停并继续）', async () => {
    setState({
      snapshot: snapshot({ phase: 'readyToInstall', update: info }),
      confirmOpen: true,
      activity: { uploadIds: ['u1', 'u2'], downloadIds: ['d1'], uploads: 2, downloads: 1, total: 3 },
    });
    const html = await render();
    expect(html).toContain('data-title="确认安装更新"');
    expect(html).toContain('data-testid="update-confirm"');
    expect(html).toContain('有传输任务正在进行');
    expect(html).toMatch(/data-testid="update-upload-count"[^>]*>2</);
    expect(html).toMatch(/data-testid="update-download-count"[^>]*>1</);
    expect(html).toContain('data-testid="update-confirm-pause"');
    expect(html).toContain('暂停任务并继续');
    expect(html).toContain('data-testid="update-confirm-continue"');
    expect(html).toContain('仍然继续安装');
    expect(html).toContain('稍后安装');
    expect(html).toContain('v0.3.0');
    expect(html).not.toContain('data-testid="update-panel"');
    expect(html).not.toContain('data-testid="update-install-button"');
  });

  it('没有活动任务时只需普通确认，不展示暂停按钮', async () => {
    setState({
      snapshot: snapshot({ phase: 'readyToInstall', update: info }),
      confirmOpen: true,
      activity: { uploadIds: [], downloadIds: [], uploads: 0, downloads: 0, total: 0 },
    });
    const html = await render();
    expect(html).toContain('确认安装此更新');
    expect(html).toMatch(/data-testid="update-upload-count"[^>]*>0</);
    expect(html).toMatch(/data-testid="update-download-count"[^>]*>0</);
    expect(html).toContain('data-testid="update-confirm-continue"');
    expect(html).toContain('继续安装');
    expect(html).not.toContain('data-testid="update-confirm-pause"');
    expect(html).not.toContain('仍然继续安装');
  });

  it('确认阶段暂停/安装仍进行中时按钮禁用，且展示后端阻断原因', async () => {
    setState({
      snapshot: snapshot({ phase: 'readyToInstall', update: info }),
      confirmOpen: true,
      activity: { uploadIds: ['u1'], downloadIds: [], uploads: 1, downloads: 0, total: 1 },
      pausingTasks: true,
      notice: { code: 'ERR_UPDATE_ACTIVE_TASKS', message: '仍有 1 个上传任务处于活动状态', stage: 'install' },
    });
    const html = await render();
    expect(html).toContain('正在暂停任务');
    expect(html).toContain('data-testid="update-confirm-error"');
    expect(html).toContain('仍有 1 个上传任务处于活动状态');
    expect(html).toMatch(/data-testid="update-confirm-pause"[^>]*disabled/u);
    expect(html).toMatch(/data-testid="update-confirm-continue"[^>]*disabled/u);
  });
});

describe('UpdaterDialog 重启前活动任务提醒', () => {
  it('待重启且有活动任务：显示真实数量、三种决策和重启文案，不混用安装文案', async () => {
    setState({
      snapshot: snapshot({ phase: 'installedPendingRestart', update: info }),
      confirmOpen: true,
      confirmPurpose: 'restart',
      activity: activeActivity(),
    });
    const html = await render();
    expect(html).toContain('data-title="确认重启应用"');
    expect(html).toContain('有传输任务正在进行');
    expect(html).toMatch(/data-testid="update-upload-count"[^>]*>2</);
    expect(html).toMatch(/data-testid="update-download-count"[^>]*>1</);
    expect(html).toContain('重启会关闭 139PanNext');
    expect(html).toContain('未完成的任务不会自动恢复');
    expect(html).toContain('data-testid="update-confirm-pause"');
    expect(html).toContain('暂停任务并继续');
    expect(html).toContain('待确认没有活动任务后再开始重启');
    expect(html).toContain('data-testid="update-confirm-continue"');
    expect(html).toContain('仍然继续重启');
    expect(html).toContain('稍后重启');
    expect(html).not.toContain('稍后安装');
    expect(html).not.toContain('仍然继续安装');
    expect(html).not.toContain('将安装版本');
    expect(html).not.toContain('data-testid="update-restart-button"');
  });

  it('待重启且无活动任务：只需普通确认，不显示暂停按钮', async () => {
    setState({
      snapshot: snapshot({ phase: 'installedPendingRestart', update: info }),
      confirmOpen: true,
      confirmPurpose: 'restart',
      activity: noActivity(),
    });
    const html = await render();
    expect(html).toContain('data-title="确认重启应用"');
    expect(html).toContain('确认重启应用以完成更新');
    expect(html).toContain('应用将立即关闭并重新启动');
    expect(html).toMatch(/data-testid="update-upload-count"[^>]*>0</);
    expect(html).toContain('data-testid="update-confirm-continue"');
    expect(html).toContain('继续重启');
    expect(html).not.toContain('data-testid="update-confirm-pause"');
    expect(html).not.toContain('仍然继续重启');
    expect(html).not.toContain('继续安装');
  });

  it('重启确认中禁用决策按钮并显示后端复查阻断原因', async () => {
    setState({
      snapshot: snapshot({ phase: 'installedPendingRestart', update: info }),
      confirmOpen: true,
      confirmPurpose: 'restart',
      activity: activeActivity(),
      notice: {
        code: 'ERR_UPDATE_ACTIVE_TASKS',
        message: '检测到 1 个活动上传/下载任务，未确认前不会重启应用。',
        stage: 'restart',
      },
      restartPending: true,
    });
    const html = await render();
    expect(html).toContain('data-testid="update-confirm-error"');
    expect(html).toContain('未确认前不会重启应用');
    expect(html).toContain('正在重启…');
    expect(html).toMatch(/data-testid="update-confirm-pause"[^>]*disabled/u);
    expect(html).toMatch(/data-testid="update-confirm-continue"[^>]*disabled/u);
  });
});
