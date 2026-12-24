import { describe, expect, it } from 'vitest';
import { caIdFromNode, parseShareInput } from './share';

describe('share utils', () => {
  it('解析 link_id 与 link_id#提取码', () => {
    const r = parseShareInput('AbCd1234');
    expect(r.links).toEqual([{ linkId: 'AbCd1234', password: '' }]);
    expect(r.invalidTokens).toEqual([]);

    const r2 = parseShareInput('AbCd1234#pwd9');
    expect(r2.links).toEqual([{ linkId: 'AbCd1234', password: 'pwd9' }]);
  });

  it('支持逗号、中文逗号、分号与空白分隔多个链接并去重', () => {
    const r = parseShareInput('id1111#pw1，id2222；id1111#pw1\nid3333  invalid??');
    expect(r.links.map((l) => l.linkId)).toEqual(['id1111', 'id2222', 'id3333']);
    expect(r.invalidTokens).toEqual(['invalid??']);
  });

  it('支持完整 https 链接解析 query 中的 linkId', () => {
    const r = parseShareInput('https://yun.139.com/web/share?linkId=xyz9876&password=8888');
    expect(r.links.length).toBe(1);
    expect(r.links[0].linkId).toBe('xyz9876');
    expect(r.links[0].password).toBe('8888');
  });

  it('空输入返回空结果', () => {
    expect(parseShareInput('   ')).toEqual({ links: [], invalidTokens: [] });
  });

  it('复合 id 提取末段 caId', () => {
    expect(caIdFromNode('lid1|pw2|co999')).toBe('co999');
    expect(caIdFromNode('co999')).toBe('co999');
  });
});
