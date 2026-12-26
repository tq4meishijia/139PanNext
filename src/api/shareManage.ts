// “我的分享” IPC 封装：创建分享、列出我发出/我收到的分享、取消分享。
// 对应 Tauri 命令 create_share / list_my_shares / revoke_shares（commands/share_manage.rs）。
import { invokeCmd } from './client';
import type {
  CreatedShare,
  CreateSharePayload,
  RevokeSharesResult,
  SharePage,
  ShareTab,
} from '../types/shareManage';
import { SHARE_PAGE_SIZE } from '../utils/shareManage';

export const shareManageApi = {
  /** 创建分享（仅 personal_new 域；1..=50 项；expires=7d/1d/permanent；password=auto/none）。 */
  create(payload: CreateSharePayload): Promise<CreatedShare> {
    return invokeCmd<CreatedShare>('create_share', {
      itemIds: payload.itemIds,
      expires: payload.expires,
      password: payload.password,
    });
  },

  /** 列出我的分享。qryType：1 我发出的、2 我收到的；page 从 1 开始。 */
  list(qryType: ShareTab, page: number, pageSize: number = SHARE_PAGE_SIZE): Promise<SharePage> {
    return invokeCmd<SharePage>('list_my_shares', { qryType, page, pageSize });
  },

  /** 取消分享（后端逐个调用 delOutLink，返回逐项成败）。 */
  revoke(linkIds: string[]): Promise<RevokeSharesResult> {
    return invokeCmd<RevokeSharesResult>('revoke_shares', { linkIds });
  },
};
