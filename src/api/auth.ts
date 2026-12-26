import type { AccountSummary, AppStatus, LoginProgress, Quota } from '../types/api';
import { invokeCmd } from './client';

export const authApi = {
  getStatus: () => invokeCmd<AppStatus>('get_status'),
  getQuota: () => invokeCmd<Quota>('get_quota'),
  refreshSession: () => invokeCmd<AppStatus>('refresh_session'),
  appVersion: () => invokeCmd<string>('app_version'),

  loginEmbeddedStart: () => invokeCmd<LoginProgress>('login_embedded_start'),
  loginEmbeddedCancel: () => invokeCmd<void>('login_embedded_cancel'),
  loginExternalStart: () => invokeCmd<LoginProgress>('login_external_start'),
  loginExternalCancel: () => invokeCmd<void>('login_external_cancel'),
  getLoginProgress: () => invokeCmd<LoginProgress>('get_login_progress'),

  loginWithAuthorization: (authorization: string) =>
    invokeCmd<AppStatus>('login_with_authorization', { authorization }),
  loginWithPassword: (username: string, password: string, smsCode?: string | null) =>
    invokeCmd<AppStatus>('login_with_password', { username, password, smsCode: smsCode || null }),
  loginWithMailCookies: (mailCookies: string) =>
    invokeCmd<AppStatus>('login_with_mail_cookies', { mailCookies }),
  logout: () => invokeCmd<void>('logout'),
  importLegacyConfig: () => invokeCmd<AppStatus>('import_legacy_config'),

  listAccounts: () => invokeCmd<AccountSummary[]>('list_accounts'),
  switchAccount: (accountKey: string) => invokeCmd<AppStatus>('switch_account', { accountKey }),
  removeAccount: (accountKey: string) => invokeCmd<AppStatus>('remove_account', { accountKey }),
};
