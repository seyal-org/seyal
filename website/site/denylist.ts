// Hashed denylist matcher (PRODUCTION-PLAN section 2, truth lint rule 2). Node only. The names are not in any
// tracked file: site/denylist.sha256 holds SHA-256 hashes of normalised words and word pairs.
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

const sha = (s: string) => createHash('sha256').update(s).digest('hex');

export function loadDenylist(path = join(process.cwd(), 'site', 'denylist.sha256')): Set<string> {
  return new Set(
    readFileSync(path, 'utf8')
      .split('\n')
      .map((l) => l.trim())
      .filter((l) => /^[0-9a-f]{64}$/.test(l)),
  );
}

/** Words of `text`, lower-case, letters and digits only (so "ab-cd" and "abcd" give the same word). */
export function words(text: string): string[] {
  return text
    .toLowerCase()
    .split(/[^\p{L}\p{N}-]+/u)
    .flatMap((w) => [w.replace(/[^\p{L}\p{N}]/gu, ''), ...w.split('-').map((p) => p.replace(/[^\p{L}\p{N}]/gu, ''))])
    .filter(Boolean);
}

/** Words and adjacent word pairs of `text` whose hash is in `deny`, as hashes (never the words). */
export function deniedHashes(text: string, deny: ReadonlySet<string>): string[] {
  const ws = words(text);
  const hits = new Set<string>();
  for (let i = 0; i < ws.length; i++) {
    const one = sha(ws[i] as string);
    if (deny.has(one)) hits.add(one);
    if (i + 1 < ws.length) {
      const two = sha(`${ws[i]}${ws[i + 1]}`);
      if (deny.has(two)) hits.add(two);
    }
  }
  return [...hits];
}
