import { describe, expect, it } from 'vitest';
import { LANGS } from '@site/langs.ts';
import { langsSchema, parseLangs, RTL_SCRIPTS } from '@site/langs-schema.ts';

describe('langs data', () => {
  it('has 64 entries that pass the schema', () => {
    expect(LANGS).toHaveLength(64);
    expect(() => parseLangs(LANGS)).not.toThrow();
  });

  it('gives every entry non-empty text and a valid BCP-47 tag', () => {
    for (const e of LANGS) {
      expect(e.text.trim(), e.code).not.toBe('');
      expect(Intl.getCanonicalLocales(e.lang), e.code).toHaveLength(1);
      expect(e.reviewed, `${e.code} is not native-reviewed yet`).toBe(false);
    }
  });

  it('has unique codes', () => {
    expect(new Set(LANGS.map((e) => e.code)).size).toBe(LANGS.length);
  });

  it('leaves Bengali out on purpose', () => {
    expect(LANGS.some((e) => e.code === 'bn' || /bengali|bangla/i.test(e.language) || e.script === 'Bengali')).toBe(false);
  });

  it('marks Tamil as the only origin', () => {
    expect(LANGS.filter((e) => e.origin).map((e) => e.code)).toEqual(['ta']);
  });

  it('knows the right-to-left scripts it lists', () => {
    const rtl = LANGS.filter((e) => RTL_SCRIPTS.has(e.script)).map((e) => e.code);
    for (const code of ['ar', 'he', 'fa', 'ur', 'syr', 'dv', 'nqo']) expect(rtl).toContain(code);
  });

  it('rejects malformed data', () => {
    const ok = LANGS[0];
    expect(langsSchema.safeParse([{ ...ok, text: '' }]).success).toBe(false);
    expect(langsSchema.safeParse([{ ...ok, lang: 'not a tag' }]).success).toBe(false);
    expect(langsSchema.safeParse([ok, ok]).success).toBe(false);
    expect(langsSchema.safeParse([{ ...ok, extra: 1 }]).success).toBe(false);
  });
});
