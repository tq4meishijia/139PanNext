// 我的分享管理（创建 / 列表 / 取消）前端类型，与 src-tauri/src/protocol/share_manage_api.rs 对应。

export type ShareTab = 1 | 2;
export type ShareExpires = '7d' | '1d' | 'permanent';
export type SharePasswordMode = 'auto' | 'none';
export type ShareCopyField = 'url' | 'code' | 'both';

/** getOutLinkList 归一化后的单条分享。 */
export interface ShareLink {
  linkId: string;
  url: string;
  passwd: string;
  encrypt: number;
  pubType: number;
  name: string;
  objType: number;
  owner: string;
  /** 毫秒时间戳；0 表示未知 / 永久。 */
  createTime: number;
  /** 毫秒时间戳；0 表示永久有效。 */
  expireTime: number;
  isInvalid: boolean;
  /** active | expired */
  status: string;
  dlTimes: number;
  svTimes: number;
  brwTimes: number;
  thumb: string;
}

export interface SharePage {
  qryType: number;
  page: number;
  pageSize: number;
  total: number;
  hasMore: boolean;
  items: ShareLink[];
}

/** getOutLink 创建结果（含链接与提取码，仅在创建结果对话框展示/复制）。 */
export interface CreatedShare {
  linkId: string;
  linkUrl: string;
  passwd: string;
  objId: string;
  autoFillPasswdLink: string;
}

export interface CreateSharePayload {
  itemIds: string[];
  expires: ShareExpires;
  password: SharePasswordMode;
}

export interface RevokeFailure {
  linkId: string;
  error: string;
}

export interface RevokeSharesResult {
  total: number;
  succeeded: number;
  failed: RevokeFailure[];
  allSucceeded: boolean;
}
