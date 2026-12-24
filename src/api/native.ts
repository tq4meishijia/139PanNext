import type { AppPaths, SecurityInfo } from '../types/api';
import { invokeCmd } from './client';

export const nativeApi = {
  getSecurityInfo: () => invokeCmd<SecurityInfo>('get_security_info'),
  getAppPaths: () => invokeCmd<AppPaths>('get_app_paths'),
};
