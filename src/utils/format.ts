export function fmtSize(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes) || bytes < 0) return '—';
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  const units = ['KB', 'MB', 'GB', 'TB', 'PB'];
  let value = bytes;
  let idx = -1;
  do {
    value /= 1024;
    idx += 1;
  } while (value >= 1024 && idx < units.length - 1);
  const text = value >= 100 ? value.toFixed(0) : value >= 10 ? value.toFixed(1) : value.toFixed(1);
  return `${text} ${units[idx]}`;
}

export function fmtSpeed(bps: number | null | undefined): string {
  if (!bps || bps <= 0 || !Number.isFinite(bps)) return '—';
  return `${fmtSize(bps)}/s`;
}

export function fmtTime(raw: string | null | undefined): string {
  if (!raw) return '—';
  const d = new Date(raw);
  if (Number.isNaN(d.getTime())) return raw.slice(0, 16) || '—';
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function fmtBytesPair(done: number, total: number): string {
  if (!total) return `${fmtSize(done)} / 未知大小`;
  return `${fmtSize(done)} / ${fmtSize(total)}`;
}

export function splitFileName(name: string): { head: string; tail: string } {
  if (name.length <= 14) return { head: name, tail: '' };
  const dot = name.lastIndexOf('.');
  const ext = dot > 0 ? name.slice(dot) : '';
  const tailLen = Math.max(8, ext.length + 4);
  const cut = name.length - tailLen;
  if (cut <= 1) return { head: name, tail: '' };
  return { head: name.slice(0, cut), tail: name.slice(cut) };
}

export function formatGb(freeBytes: number | null | undefined): string {
  if (freeBytes === null || freeBytes === undefined || !Number.isFinite(freeBytes)) return '—';
  const gb = freeBytes / (1024 * 1024 * 1024);
  return `${gb >= 100 ? gb.toFixed(1) : gb.toFixed(1)} GB`;
}
