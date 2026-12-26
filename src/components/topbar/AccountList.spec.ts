import { describe, expect, it } from 'vitest';
import { createSSRApp, h } from 'vue';
import { renderToString } from 'vue/server-renderer';
import AccountList from './AccountList.vue';
import type { AccountSummary } from '../../types/api';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

const KEY_A = 'acct_aaaaaaaaaaaaaaaa';
const KEY_B = 'acct_bbbbbbbbbbbbbbbb';

const accounts: AccountSummary[] = [
  { accountKey: KEY_A, accountMasked: '138****8000', isCurrent: true, hasMailCookies: false, updatedAtMs: 1, lastUsedAtMs: 3 },
  { accountKey: KEY_B, accountMasked: '139****9000', isCurrent: false, hasMailCookies: true, updatedAtMs: 2, lastUsedAtMs: 2 },
  { accountKey: 'acct_cccccccccccccccc', accountMasked: 'ab***@qq.com', isCurrent: false, hasMailCookies: false, updatedAtMs: 3, lastUsedAtMs: 1 },
];

function render(props: Partial<{ accounts: AccountSummary[]; loggedIn: boolean; busyKey: string; busy: boolean }>) {
  return renderToString(
    createSSRApp({
      render: () =>
        h(AccountList, { accounts, loggedIn: true, busyKey: '', busy: false, ...props }),
    }),
  );
}

describe('AccountList 组件（F07 账号菜单列表）', () => {
  it('列出全部脱敏账号，当前账号带「当前」标记且没有切换按钮，其他账号有切换与移除按钮', async () => {
    const html = await render({});
    expect(html).toContain('138****8000');
    expect(html).toContain('139****9000');
    expect(html).toContain('ab***@qq.com');
    expect(html).toContain('data-testid="account-current-badge"');
    expect(html).toContain(`account-switch-${KEY_B}`);
    expect(html).toContain('account-switch-acct_cccccccccccccccc');
    expect(html).not.toContain(`account-switch-${KEY_A}`);
    expect(html).toContain(`account-remove-${KEY_A}`);
    expect(html).toContain(`account-remove-${KEY_B}`);
    // 列表里第一个账号是当前账号（带 current-badge），后两个没有
    expect(html.match(/account-current-badge/g)).toHaveLength(1);
    // 有 mail cookies 的账号只显示布尔标记，不显示 cookie 原文
    expect(html).toContain('Mail');
  });

  it('未登录时对已保存账号显示「登录」而不是「切换」', async () => {
    const html = await render({ loggedIn: false });
    expect(html).toMatch(/>\s*登录\s*</);
    expect(html).not.toMatch(/>\s*切换\s*</);
  });

  it('账号操作在途时禁用切换与移除按钮，避免并发切换/删除', async () => {
    const busy = await render({ busyKey: KEY_B });
    expect(busy).toContain('disabled');
    expect(busy).toContain('处理中…');
    expect(busy.match(/disabled/g)?.length).toBe(5);
    const idle = await render({});
    expect(idle).not.toContain('disabled');
  });

  it('空列表不渲染任何账号行', async () => {
    const html = await render({ accounts: [] });
    expect(html).not.toContain('account-row');
    expect(html).not.toContain('account-current-badge');
  });
});

describe('F07 账号菜单接线（静态源码契约）', () => {
  const read = (rel: string) => readFileSync(resolve(process.cwd(), rel), 'utf-8');

  it('TopToolbar 用 AccountMenu 替换登录按钮，AccountMenu 走官方登录入口与真实后端命令', () => {
    const toolbar = read('src/components/topbar/TopToolbar.vue');
    expect(toolbar).toContain('<AccountMenu />');
    expect(toolbar).toContain("import AccountMenu from './AccountMenu.vue'");
    expect(toolbar).not.toContain('data-testid="login-entry-btn"');

    const menu = read('src/components/topbar/AccountMenu.vue');
    expect(menu).toContain('data-testid="login-entry-btn"');
    expect(menu).toContain('auth.switchAccount(a.accountKey)');
    expect(menu).toContain('auth.removeAccount(target.accountKey)');
    // 二次确认：移除必须先进入 pendingRemove 确认面板，确认按钮才调用 removeAccount
    expect(menu).toContain('@remove="askRemove"');
    const list = read('src/components/topbar/AccountList.vue');
    expect(list).toContain("emit('remove', a)");
    expect(list).toContain("emit('switch', a)");
    expect(menu).toContain('data-testid="account-remove-confirm-btn"');
    expect(menu).toContain('data-testid="account-remove-cancel-btn"');
    // 添加账号/退出当前账号只打开官方登录对话框，不伪造登录
    expect(menu).toContain('auth.openLoginDialog()');
    expect(menu).not.toContain('loginWith');
    // 不在前端渲染任何 token/cookie 字段
    expect(menu).not.toContain('authorization');
    expect(menu).not.toContain('mailCookies');
  });

  it('App 启动注册账号变更视图重置；LoginDialog 的退出确认说明只移除当前账号', () => {
    const app = read('src/App.vue');
    expect(app).toContain('registerAccountViewSync()');
    const dialog = read('src/components/auth/LoginDialog.vue');
    expect(dialog).toContain('其他已保存账号会保留');
    expect(dialog).not.toContain('files.resetAfterLogout()');
  });
});
