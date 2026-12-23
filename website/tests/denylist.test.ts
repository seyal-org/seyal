import { createHash } from 'node:crypto';
import { describe, expect, it } from 'vitest';
import { deniedHashes, loadDenylist, words } from '@site/denylist.ts';

const sha = (s: string) => createHash('sha256').update(s).digest('hex');

describe('hashed denylist', () => {
  it('the tracked list is a set of 64-hex hashes and holds no plain names', () => {
    const deny = loadDenylist();
    expect(deny.size).toBeGreaterThan(10);
    for (const h of deny) expect(h).toMatch(/^[0-9a-f]{64}$/);
  });

  it('flags a word and a word pair from a synthetic list (failing fixture), reporting hashes only', () => {
    const deny = new Set([sha('zzquxel'), sha('flarpwidget')]);
    expect(deniedHashes('A plain sentence.', deny)).toEqual([]);
    expect(deniedHashes('Try ZzQuxel today', deny)).toEqual([sha('zzquxel')]);
    // An allowed exact technical string passes; the bare name next to it, or a different value, does not.
    const allowed = ['TERM_PROGRAM=zzquxel'];
    expect(deniedHashes('Set `TERM_PROGRAM=zzquxel` to turn it on.', deny, allowed)).toEqual([]);
    expect(deniedHashes('Set `TERM_PROGRAM=zzquxel`. Better than ZzQuxel.', deny, allowed)).toEqual([sha('zzquxel')]);
    expect(deniedHashes('Set `OTHER_PROGRAM=zzquxel` instead.', deny, allowed)).toEqual([sha('zzquxel')]);
    expect(deniedHashes('the Flarp Widget app', deny)).toEqual([sha('flarpwidget')]);
    expect(deniedHashes('Flarp-Widget', deny)).toEqual([sha('flarpwidget')]);
    expect(deniedHashes('flarp, widget', deny)).toEqual([sha('flarpwidget')]);
  });

  it('normalises punctuation and case', () => {
    expect(words('Zz-Quxel, (Foo)!')).toEqual(expect.arrayContaining(['zzquxel', 'zz', 'quxel', 'foo']));
  });
});
