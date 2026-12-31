import { describe, expect, it } from 'vitest';
import { LANGS } from '@site/langs.ts';
import { PUBLIC_LANGS } from '@site/public-langs.ts';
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

  it('publishes a subset of the full set, spelled the same way', () => {
    expect(PUBLIC_LANGS.map((e) => e.code)).toEqual(['en', 'ta', 'ml', 'hi', 'kn']);
    expect(() => parseLangs(PUBLIC_LANGS)).not.toThrow();
    for (const e of PUBLIC_LANGS) expect(LANGS.find((l) => l.code === e.code)?.text, e.code).toBe(e.text);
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

  // Unicode script of the text, and the ISO 15924 code the tag must resolve to.
  const SCRIPTS: Record<string, { re: RegExp; iso: string[] }> = {
    Latin: { re: /^[\p{Script=Latin}\p{M}\u2019'-]+$/u, iso: ['Latn'] },
    Cyrillic: { re: /^\p{Script=Cyrillic}+$/u, iso: ['Cyrl'] },
    Greek: { re: /^\p{Script=Greek}+$/u, iso: ['Grek'] },
    Armenian: { re: /^\p{Script=Armenian}+$/u, iso: ['Armn'] },
    Georgian: { re: /^\p{Script=Georgian}+$/u, iso: ['Geor'] },
    Hebrew: { re: /^\p{Script=Hebrew}+$/u, iso: ['Hebr'] },
    Arabic: { re: /^[\p{Script=Arabic}\p{M}]+$/u, iso: ['Arab'] },
    Devanagari: { re: /^[\p{Script=Devanagari}\p{M}]+$/u, iso: ['Deva'] },
    Gurmukhi: { re: /^[\p{Script=Gurmukhi}\p{M}]+$/u, iso: ['Guru'] },
    Gujarati: { re: /^[\p{Script=Gujarati}\p{M}]+$/u, iso: ['Gujr'] },
    Odia: { re: /^[\p{Script=Oriya}\p{M}]+$/u, iso: ['Orya'] },
    Tamil: { re: /^[\p{Script=Tamil}\p{M}]+$/u, iso: ['Taml'] },
    Telugu: { re: /^[\p{Script=Telugu}\p{M}]+$/u, iso: ['Telu'] },
    Kannada: { re: /^[\p{Script=Kannada}\p{M}]+$/u, iso: ['Knda'] },
    Malayalam: { re: /^[\p{Script=Malayalam}\p{M}]+$/u, iso: ['Mlym'] },
    Sinhala: { re: /^[\p{Script=Sinhala}\p{M}]+$/u, iso: ['Sinh'] },
    Thai: { re: /^[\p{Script=Thai}\p{M}]+$/u, iso: ['Thai'] },
    Lao: { re: /^[\p{Script=Lao}\p{M}]+$/u, iso: ['Laoo'] },
    Khmer: { re: /^[\p{Script=Khmer}\p{M}]+$/u, iso: ['Khmr'] },
    Myanmar: { re: /^[\p{Script=Myanmar}\p{M}]+$/u, iso: ['Mymr'] },
    Tibetan: { re: /^[\p{Script=Tibetan}\p{M}]+$/u, iso: ['Tibt'] },
    Han: { re: /^\p{Script=Han}+$/u, iso: ['Hans', 'Hant', 'Hani'] },
    Katakana: { re: /^[\p{Script=Katakana}\u30fc]+$/u, iso: ['Jpan', 'Kana'] },
    Hangul: { re: /^\p{Script=Hangul}+$/u, iso: ['Kore', 'Hang'] },
    Ethiopic: { re: /^\p{Script=Ethiopic}+$/u, iso: ['Ethi'] },
    Tifinagh: { re: /^\p{Script=Tifinagh}+$/u, iso: ['Tfng'] },
    Thaana: { re: /^[\p{Script=Thaana}\p{M}]+$/u, iso: ['Thaa'] },
    'N\u2019Ko': { re: /^[\p{Script=Nko}\p{M}]+$/u, iso: ['Nkoo'] },
    Syriac: { re: /^[\p{Script=Syriac}\p{M}]+$/u, iso: ['Syrc'] },
    'Ol Chiki': { re: /^\p{Script=Ol_Chiki}+$/u, iso: ['Olck'] },
    Javanese: { re: /^[\p{Script=Javanese}\p{M}]+$/u, iso: ['Java'] },
  };

  it('writes each name in the script it declares', () => {
    for (const e of LANGS) {
      const spec = SCRIPTS[e.script];
      expect(spec, `unknown script ${e.script}`).toBeDefined();
      expect(spec?.re.test(e.text), `${e.code} ${e.text} is not ${e.script}`).toBe(true);
    }
  });

  it('tags resolve to the script the text uses (explicit subtag when the language defaults to another)', () => {
    for (const e of LANGS) {
      const resolved = new Intl.Locale(e.lang).maximize().script ?? '';
      expect(SCRIPTS[e.script]?.iso, `${e.code}: ${e.lang} resolves to ${resolved}, text is ${e.script}`).toContain(resolved);
    }
    expect(LANGS.find((e) => e.code === 'jv')?.lang).toBe('jv-Java');
  });
});
