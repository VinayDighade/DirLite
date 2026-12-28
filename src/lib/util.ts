import type { RawValue, SearchHit } from './types';

export function isMac(): boolean {
  return navigator.userAgent.includes('Mac');
}

/** Cmd on macOS, Ctrl elsewhere. */
export function modKey(e: KeyboardEvent): boolean {
  return isMac() ? e.metaKey : e.ctrlKey;
}

export const MOD_LABEL = isMac() ? '⌘' : 'Ctrl+';

export function textValue(text: string): RawValue {
  return { kind: 'text', data: text };
}

export function bytesToBase64(bytes: ArrayLike<number>): string {
  let binary = '';
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    const slice = Array.prototype.slice.call(bytes, i, i + chunk) as number[];
    binary += String.fromCharCode(...slice);
  }
  return btoa(binary);
}

/** Clipboard text for "Copy raw": the text itself, or Base64 for binary values. */
export function rawToCopyText(raw: RawValue): string {
  return raw.kind === 'text' ? raw.data : bytesToBase64(raw.data);
}

export async function copyText(text: string): Promise<void> {
  await navigator.clipboard.writeText(text);
}

export function newId(): string {
  return crypto.randomUUID();
}

export function looksLikeDn(query: string): boolean {
  return /^[A-Za-z][\w-]*\s*=/.test(query.trim());
}

/** Substring matches score highest; otherwise ordered-subsequence matching with adjacency bonus. */
export function fuzzyScore(query: string, text: string): number | null {
  const q = query.trim().toLowerCase();
  const t = text.toLowerCase();
  if (!q) return 0;
  const direct = t.indexOf(q);
  if (direct >= 0) return 1000 - direct;
  let score = 0;
  let from = 0;
  let prev = -2;
  for (const ch of q) {
    const idx = t.indexOf(ch, from);
    if (idx < 0) return null;
    score += idx === prev + 1 ? 10 : 1;
    prev = idx;
    from = idx + 1;
  }
  return score;
}

/** CSV cell with RFC 4180 quoting and spreadsheet formula-injection protection. */
export function csvCell(value: string): string {
  let v = value;
  if (/^[=+\-@|\t\r]/.test(v) || /^[=+\-@|]/.test(v.trimStart())) v = `'${v}`;
  return /[",\n\r]/.test(v) ? `"${v.replace(/"/g, '""')}"` : v;
}

function findAttr(hit: SearchHit, name: string): string[] | undefined {
  const key = Object.keys(hit.attributes).find((k) => k.toLowerCase() === name.toLowerCase());
  return key ? hit.attributes[key] : undefined;
}

export function uniqueAttributes(names: string[]): string[] {
  const seen = new Set<string>();
  return names.filter((name) => {
    const key = name.toLowerCase();
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

/** Compare unordered values while accounting for duplicates. */
export function sameValues(a: string[], b: string[]): boolean {
  if (a.length !== b.length) return false;
  const counts = new Map<string, number>();
  for (const value of b) counts.set(value, (counts.get(value) ?? 0) + 1);
  for (const value of a) {
    const count = counts.get(value) ?? 0;
    if (count === 0) return false;
    counts.set(value, count - 1);
  }
  return true;
}

export function resultColumns(hits: SearchHit[], requested: string[]): string[] {
  const explicit = requested.filter((a) => a !== '*' && a !== '+' && a !== '1.1');
  if (explicit.length > 0) return uniqueAttributes(explicit);
  return Array.from(new Set(hits.flatMap((h) => Object.keys(h.attributes))))
    .sort((a, b) => a.localeCompare(b))
    .slice(0, 50);
}

export function hitsToCsv(hits: SearchHit[], requested: string[]): string {
  const columns = resultColumns(hits, requested);
  const header = ['dn', ...columns].map(csvCell).join(',');
  const lines = hits.map((h) =>
    [h.dn, ...columns.map((c) => (findAttr(h, c) ?? []).join('; '))].map(csvCell).join(','),
  );
  return [header, ...lines].join('\r\n') + '\r\n';
}

export function firstValue(hit: SearchHit, name: string): string {
  return (findAttr(hit, name) ?? [])[0] ?? '';
}

export function withoutKey<T>(record: Record<string, T>, key: string): Record<string, T> {
  const copy = { ...record };
  delete copy[key];
  return copy;
}

/** Escape-aware split: `cn=Doe\, Jane,ou=People` gives two parts (G3.5). */
export function splitDn(dn: string): string[] {
  const parts: string[] = [];
  let current = '';
  for (let i = 0; i < dn.length; i++) {
    if (dn[i] === '\\' && i + 1 < dn.length) current += dn[i] + dn[++i];
    else if (dn[i] === ',') {
      parts.push(current.trimStart());
      current = '';
    } else current += dn[i];
  }
  parts.push(current.trimStart());
  return parts.filter(Boolean);
}
