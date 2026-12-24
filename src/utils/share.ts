export interface ParsedShareLink {
  linkId: string;
  password: string;
}

export interface ShareParseResult {
  links: ParsedShareLink[];
  invalidTokens: string[];
}

export function extractShareFromUrl(url: string): ParsedShareLink | null {
  try {
    const u = new URL(url);
    if (!/(^|\.)139\.com$|(^|\.)10086\.cn$/.test(u.hostname)) return null;
    const hash = u.hash.replace(/^#/, '');
    const params = new URLSearchParams(u.search);
    const hashParams = new URLSearchParams(hash);
    const linkId = params.get('linkId') || params.get('link_id') || hashParams.get('linkId') || '';
    let password = params.get('password') || params.get('pwd') || hashParams.get('password') || '';
    const pathMatch = u.pathname.match(/\/(?:share|web\/share|link)\/([A-Za-z0-9_-]{6,})/i);
    const finalId = linkId || (pathMatch ? pathMatch[1] : '');
    if (!finalId) return null;
    if (!password) {
      const rawHash = hash.split(/[?&]/)[0];
      if (rawHash && !rawHash.includes('=') && /^[A-Za-z0-9]{4}$/.test(rawHash)) password = rawHash;
    }
    return { linkId: finalId, password };
  } catch {
    return null;
  }
}

export function parseShareInput(raw: string): ShareParseResult {
  const tokens = raw
    .split(/[,，;；\s]+/)
    .map((t) => t.trim())
    .filter(Boolean);
  const links: ParsedShareLink[] = [];
  const invalidTokens: string[] = [];
  const seen = new Set<string>();
  for (const token of tokens) {
    let parsed: ParsedShareLink | null = null;
    if (token.startsWith('http://') || token.startsWith('https://')) {
      parsed = extractShareFromUrl(token);
      if (!parsed) {
        const clean = token.replace(/^https?:\/\//, '').split(/[?#]/)[0].split('/').filter(Boolean).pop() || '';
        if (clean) parsed = { linkId: clean, password: '' };
      }
    } else {
      const [idPart, pwdPart] = token.split('#');
      const linkId = (idPart || '').trim();
      if (/^[A-Za-z0-9_-]{4,}$/.test(linkId)) {
        parsed = { linkId, password: (pwdPart || '').trim() };
      }
    }
    if (parsed) {
      const key = `${parsed.linkId}#${parsed.password}`;
      if (!seen.has(key)) {
        seen.add(key);
        links.push(parsed);
      }
    } else {
      invalidTokens.push(token);
    }
  }
  return { links, invalidTokens };
}

export function caIdFromNode(nodeId: string): string {
  const parts = nodeId.split('|');
  return parts[parts.length - 1] || nodeId;
}
