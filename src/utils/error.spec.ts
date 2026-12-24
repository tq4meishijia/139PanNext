import { describe, expect, it } from 'vitest';
import { parseIpcError } from './error';

describe('parseIpcError', () => {
  it('解析短信风控前缀 SMS_REQUIRED 并提取风控码', () => {
    const r = parseIpcError('SMS_REQUIRED:PML401010062');
    expect(r.code).toBe('SMS_REQUIRED');
    expect(r.riskCode).toBe('PML401010062');
    expect(r.message).toContain('PML401010062');
    expect(r.message).toContain('6 位验证码');
  });

  it('解析统一 ERR_<CODE>:<中文消息> 前缀，保留消息内部冒号', () => {
    const r = parseIpcError('ERR_ARIA2_CONNECT:aria2 下载引擎连接失败: RPC 超时');
    expect(r.code).toBe('ERR_ARIA2_CONNECT');
    expect(r.message).toBe('aria2 下载引擎连接失败: RPC 超时');
  });

  it('支持 ERR_PATH_INVALID / ERR_PATH_NOT_WRITABLE 路径校验错误码', () => {
    const a = parseIpcError('ERR_PATH_INVALID:目录名不能以空格或点号结尾');
    expect(a.code).toBe('ERR_PATH_INVALID');
    expect(a.message).toBe('目录名不能以空格或点号结尾');
    const b = parseIpcError('ERR_PATH_NOT_WRITABLE:下载路径不可写');
    expect(b.code).toBe('ERR_PATH_NOT_WRITABLE');
  });

  it('无 ERR_ 前缀或非字符串输入回退为 ERR_UNKNOWN，空消息给默认中文', () => {
    expect(parseIpcError('something went wrong')).toEqual({ code: 'ERR_UNKNOWN', message: 'something went wrong' });
    expect(parseIpcError('')).toEqual({ code: 'ERR_UNKNOWN', message: '操作失败，请稍后重试' });
    expect(parseIpcError(new Error('boom'))).toEqual({ code: 'ERR_UNKNOWN', message: 'boom' });
    expect(parseIpcError(':not-error-prefix:x').code).toBe('ERR_UNKNOWN');
  });
});
