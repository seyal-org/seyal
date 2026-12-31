import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { LANGS } from '@site/langs.ts';
import { PUBLIC_LANGS } from '@site/public-langs.ts';
import { ATLAS_MAX, atlasFits, atlasKey, BASE, BASE_INDEX, GAP, graphemes, isMissingGlyph, planUnits, TOFU_PROBES, WORD_MODE, type Script } from '@/components/scenes/cellfield/atlas';
import { PHONE_MAX_WIDTH, TABLET_MAX_WIDTH, decideMode, dprCap, heroProfile } from '@/components/scenes/cellfield/decide';
import { fitWord, inkBounds, MASK_THRESHOLD, sampleCoverage } from '@/components/scenes/cellfield/mask';
import { Buf, paintHero, PROMPT, scriptOrder, tint } from '@/components/scenes/cellfield/scene';
import { HUES } from '@/components/scenes/cellfield/palette';

describe('fallback decision', () => {
  it('falls back without WebGL2 or after a context loss', () => {
    expect(decideMode({ webgl2: false, motion: 'on', lost: false })).toBe('fallback');
    expect(decideMode({ webgl2: true, motion: 'on', lost: true })).toBe('fallback');
    expect(decideMode({ webgl2: false, motion: 'off', lost: false })).toBe('fallback');
  });
  it('draws one still frame with motion off and animates with motion on', () => {
    expect(decideMode({ webgl2: true, motion: 'off', lost: false })).toBe('still');
    expect(decideMode({ webgl2: true, motion: 'on', lost: false })).toBe('live');
  });
  it('profiles: desktop 13 px, tablet 10 px, phones a fine silhouette grid', () => {
    expect(heroProfile(1440, 900, false)).toMatchObject({ fontPx: 13, silhouette: false, fill: 0.9, radius: 8 });
    expect(heroProfile(1024, 768, false).fontPx).toBe(13);
    expect(heroProfile(768, 1024, false)).toMatchObject({ fontPx: 10, silhouette: false });
    for (const w of [360, 390, 412, 600]) expect(heroProfile(w, 844, true)).toMatchObject({ fontPx: 7, silhouette: true });
    // landscape phone
    expect(heroProfile(844, 390, true).silhouette).toBe(true);
    expect(heroProfile(1180, 820, true).silhouette).toBe(false);
    expect(heroProfile(390, 844, true).fill).toBeGreaterThan(0.95);
    expect(dprCap(false)).toBe(2);
    expect(dprCap(true)).toBe(1.5);
  });
});

describe('atlas planning', () => {
  const fixed = (w: number) => () => w;
  it('splits Latin and Indic names into grapheme clusters', () => {
    expect(graphemes('Seyal')).toEqual(['S', 'e', 'y', 'a', 'l']);
    // Consonant + vowel sign stays together, and the virama cluster too.
    const ta = graphemes('செயல்');
    expect(ta.join('')).toBe('செயல்');
    expect(ta.length).toBeLessThan(Array.from('செயல்').length);
  });
  it('keeps joined scripts whole', () => {
    expect(WORD_MODE.has('Arabic')).toBe(true);
    expect(planUnits({ text: 'सेयल', script: 'Devanagari' }, fixed(28), 8)).toEqual([{ t: 'सेयल', tiles: 4 }]);
    expect(planUnits({ text: 'سيال', script: 'Arabic' }, fixed(10), 8)).toEqual([{ t: 'سيال', tiles: 2 }]);
    expect(planUnits({ text: 'เซยัล', script: 'Thai' }, fixed(8), 8)).toHaveLength(1);
  });
  it('gives wide clusters more tiles, capped at four', () => {
    expect(planUnits({ text: 'ab', script: 'Latin' }, fixed(8), 8).map((u) => u.tiles)).toEqual([1, 1]);
    expect(planUnits({ text: 'x', script: 'Han' }, fixed(16), 8)[0]?.tiles).toBe(2);
    expect(planUnits({ text: 'x', script: 'Han' }, fixed(500), 8)[0]?.tiles).toBe(4);
  });
  it('builds a key that changes with dpr, font size and names only', () => {
    const base = { dpr: 2, fontPx: 13, lineHeight: 1.02, langs: LANGS };
    expect(atlasKey(base)).toBe(atlasKey({ ...base }));
    expect(atlasKey({ ...base, dpr: 1 })).not.toBe(atlasKey(base));
    expect(atlasKey({ ...base, fontPx: 10 })).not.toBe(atlasKey(base));
    expect(atlasKey({ ...base, langs: LANGS.slice(1) })).not.toBe(atlasKey(base));
  });
  it('has printable ASCII plus the gap dot as base glyphs', () => {
    expect(BASE).toHaveLength(96);
    expect(BASE_INDEX.get('$')).toBeDefined();
    expect(BASE_INDEX.get(GAP)).toBe(95);
  });
});

describe('mask sampling', () => {
  it('averages alpha per cell and applies the threshold', () => {
    // 8x4 plane, cells 4x2: left cell fully inked, right cell a quarter inked.
    const W = 8;
    const H = 4;
    const a = new Uint8Array(W * H);
    for (let y = 0; y < 2; y++) for (let x = 0; x < 4; x++) a[y * W + x] = 255;
    a[0 * W + 4] = 255;
    a[1 * W + 5] = 255;
    const m = sampleCoverage(a, W, H, 2, 2, 4, 2);
    expect(m.cov[0]).toBe(1);
    expect(m.cov[1]).toBeCloseTo(0.25);
    expect(m.cov[2]).toBe(0);
    expect(m.cov[1]).toBeLessThan(MASK_THRESHOLD);
  });
  it('records where each horizontal run starts', () => {
    const W = 6;
    const a = new Uint8Array(W);
    [1, 2, 4].forEach((x) => (a[x] = 255));
    const m = sampleCoverage(a, W, 1, 6, 1, 1, 1);
    expect(Array.from(m.start)).toEqual([0, 1, 1, 1, 4, 4]);
  });
  it('finds ink bounds and fits the word inside the area', () => {
    const a = new Uint8Array(10 * 10);
    a[2 * 10 + 3] = 9;
    a[5 * 10 + 7] = 200;
    expect(inkBounds(a, 10, 10)).toEqual({ x0: 3, y0: 2, x1: 8, y1: 6 });
    expect(inkBounds(new Uint8Array(4), 2, 2)).toBeNull();
    const fit = fitWord(1000, 20, 300, { left: 10, width: 800, ascent: 150, height: 400 });
    // height-limited: 300/400 = 0.75 < 900/800
    expect(fit.k).toBeCloseTo(0.75);
    const wide = fitWord(400, 0, 1000, { left: 0, width: 800, ascent: 100, height: 300 }, 0.9);
    expect(wide.k).toBeCloseTo(0.45);
    expect(wide.x).toBeCloseTo((400 - 800 * 0.45) / 2);
  });
});

function fakeScripts(): Script[] {
  let next = BASE.length;
  const scripts = LANGS.map((l) => {
    const units = planUnits(l, () => 6, 8).map((u) => {
      const id = next;
      next += u.tiles;
      return { ...u, id };
    });
    const ids = units.flatMap((u) => Array.from({ length: u.tiles }, (_, k) => u.id + k));
    return { ...l, units, fam: 'x', map: Uint16Array.from([...ids, 95]), col: [0, 0, 0] as const } satisfies Script;
  });
  tint(scripts);
  return scripts;
}

describe('hero scene', () => {
  const scripts = fakeScripts();
  const cols = 40;
  const rows = 12;
  // A solid bar of cells in rows 3..8, columns 4..35.
  const cov = new Float32Array(cols * rows);
  for (let y = 3; y < 9; y++) for (let x = 4; x < 36; x++) cov[y * cols + x] = 1;
  const mask = sampleCoverage(new Uint8Array(1), 1, 1, 1, 1, 1, 1);
  const input = { mask: { ...mask, cols, rows, cov, start: new Int16Array(cols * rows).fill(4) }, scripts, order: scriptOrder(scripts), cw: 8, ch: 13, radius: 8, silhouette: false, hp: null, tick: 0 };

  it('treats every language alike: list order, hues in turn', () => {
    expect(scriptOrder(scripts)).toEqual(scripts.map((_, i) => i));
    scripts.forEach((s, i) => expect(s.col, s.code).toEqual(HUES[(i + 1) % HUES.length]));
  });
  it('gives no published language a colour of its own', () => {
    const published = PUBLIC_LANGS.map((l, i) => ({ code: l.code, hue: (i + 1) % HUES.length }));
    expect(published.filter((p) => p.hue === 1).length).not.toBe(1);
  });
  it('shows only the prompt at q=0 and fills every letter cell at q=1', () => {
    const b = new Buf(cols, rows);
    paintHero(b, 0, input);
    for (let y = 3; y < 9; y++) for (let x = 4; x < 36; x++) expect(b.bg[(y * cols + x) * 4]).toBe(22); // panel
    paintHero(b, 1, input);
    let filled = 0;
    for (let y = 3; y < 9; y++) for (let x = 4; x < 36; x++) if ((b.bg[(y * cols + x) * 4] ?? 0) !== 22) filled++;
    expect(filled).toBe(6 * 32);
    // prompt text is on row 0 once typed
    expect(b.g[1]).toBe(BASE_INDEX.get(PROMPT[0] ?? ''));
  });
  it('reports the script under the pointer and shimmers only inside letters', () => {
    const b = new Buf(cols, rows);
    const inside = paintHero(b, 1, { ...input, hp: [10, 5] });
    expect(inside.hovered).not.toBeNull();
    // The lens reads one script wherever the pointer is; no pointer, no lens.
    const outside = paintHero(b, 1, { ...input, hp: [10, 1] });
    expect(outside.hovered).not.toBeNull();
    expect(paintHero(b, 1, { ...input, hp: null }).hovered).toBeNull();
    // cells away from the pointer are unchanged by it
    const plain = new Buf(cols, rows);
    paintHero(plain, 1, input);
    const hot = new Buf(cols, rows);
    paintHero(hot, 1, { ...input, hp: [10, 5], tick: 3 });
    const far = (7 * cols + 34) * 4;
    expect(hot.bg[far]).toBe(plain.bg[far]);
    // backdrop (outside the mask) is identical with and without the pointer, away from the lens
    const back = (10 * cols + 36) * 4;
    expect(hot.bg[back]).toBe(plain.bg[back]);
    expect(hot.g[10 * cols + 36]).toBe(plain.g[10 * cols + 36]);
    // inside the lens the backdrop lights up and reads one script
    const lens = (10 * cols + 12) * 4;
    expect(hot.bg[lens]).not.toBe(plain.bg[lens]);
  });
  it.each([3, 5])('cycles through all %i available scripts in list order', (count) => {
    const available = PUBLIC_LANGS.slice(0, count).map(({ code }) => scripts.find((script) => script.code === code)!);
    const b = new Buf(cols, rows);
    const hovered = (tick: number) => paintHero(b, 1, {
      ...input, scripts: available, order: scriptOrder(available), hp: [10, 1], tick,
    }).hovered;
    for (const [index, script] of available.entries()) {
      expect(hovered(index * 7)?.code).toBe(script.code);
      expect(hovered(index * 7 + 6)?.code).toBe(script.code);
    }
    expect(hovered(count * 7)?.code).toBe(available[0]?.code);
  });
  it('silhouette mode: letter cells are solid and the backdrop is sparser', () => {
    const sil = { ...input, silhouette: true };
    const a = new Buf(cols, rows);
    paintHero(a, 1, sil);
    const bodies = new Set<number>();
    for (let y = 4; y < 8; y++) for (let x = 6; x < 34; x++) bodies.add(a.bg[(y * cols + x) * 4] ?? 0);
    expect(Math.min(...bodies)).toBeGreaterThan(40); // every interior cell is a lit block
    const count = (b: Buf) => Array.from({ length: cols * 2 }, (_, i) => b.g[(10 * cols) + i]).filter((g) => g).length;
    const d = new Buf(cols, rows);
    paintHero(d, 1, input);
    expect(count(a)).toBeLessThan(count(d));
  });
  it('is deterministic', () => {
    const a = new Buf(cols, rows);
    const b = new Buf(cols, rows);
    paintHero(a, 0.6, input);
    paintHero(b, 0.6, input);
    expect(Array.from(a.g)).toEqual(Array.from(b.g));
    expect(Array.from(a.bg)).toEqual(Array.from(b.bg));
  });
});

describe('missing-glyph guard', () => {
  // A fake rasteriser: each character has a "shape"; the font stack draws BOX for anything it has no glyph for.
  const shapes: Record<string, string> = { ' ': 'blank', S: 'S', e: 'e', 'ܣ': 'syr1', 'ܝ': 'syr2' };
  const BOXCH = (ch: string) => (ch in shapes ? shapes[ch] : 'BOX');
  const raster = (t: string) => `${t.length}:${Array.from(t).map(BOXCH).join('+')}`;

  it('flags a name that draws the box for any character', () => {
    expect(isMissingGlyph('Se', raster)).toBe(false);
    expect(isMissingGlyph('ܣܝ', raster)).toBe(false);
    expect(isMissingGlyph('ꦱꦺ', raster)).toBe(true);
    expect(isMissingGlyph('Seꦱ', raster)).toBe(true);
  });
  it('flags a name that draws nothing', () => {
    const blank = (t: string) => (t.trim() === '' || t === 'x' ? 'blank' : 'ink');
    expect(isMissingGlyph('x', blank)).toBe(true);
  });
  it('does nothing when the stack draws nothing for the probes (no box to compare against)', () => {
    const silent = (t: string) => (Array.from(t).some((c) => c === '\u{10FFFF}' || c === '\uFFFF' || c === '\u{F0000}') || t === ' ' ? 'blank' : `ink:${t}`);
    expect(isMissingGlyph('ꦱꦺ', silent)).toBe(false);
  });
  it('probes are code points that no font covers', () => {
    expect(TOFU_PROBES.length).toBeGreaterThan(1);
    for (const p of TOFU_PROBES) expect(/\p{Cn}|\p{Co}/u.test(p)).toBe(true);
  });
});

describe('atlas limits and breakpoints', () => {
  it('fits only within the texture limit', () => {
    expect(atlasFits(512, 432, 2048)).toBe(true);
    expect(atlasFits(2049, 100, 2048)).toBe(false);
    expect(atlasFits(100, 4096, 2048)).toBe(false);
    expect(ATLAS_MAX).toBe(2048);
  });
  it('the stylesheet uses the same breakpoints as the profile', () => {
    const css = readFileSync(join(process.cwd(), 'src/components/scenes/Hero.module.css'), 'utf8');
    expect(css).toContain(`@media (max-width: ${PHONE_MAX_WIDTH}px)`);
    expect(css).toContain(`@media (max-width: ${TABLET_MAX_WIDTH}px)`);
    expect(css).not.toContain('560px');
  });
});
