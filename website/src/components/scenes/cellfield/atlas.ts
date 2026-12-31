// Glyph atlas. Base glyphs (ASCII and the gap dot) come first; then each language's name is split into
// grapheme clusters (Intl.Segmenter), every cluster is drawn whole through the system font and cut into
// 1 to 4 cell-wide tiles. Joined scripts (Arabic, Thai, ...) stay one unit so shaping is never broken.
import type { LangEntry } from '@site/langs.ts';

export const TCOLS = 32;
export const MONO = 'ui-monospace,"SF Mono",SFMono-Regular,Menlo,Monaco,Consolas,monospace';
export const SANS = 'ui-sans-serif,-apple-system,BlinkMacSystemFont,"SF Pro Text",system-ui,sans-serif';
/** The largest atlas side the hero will build. Bigger than the GPU allows (or this cap) falls back to the static word. */
export const ATLAS_MAX = 2048;
export const atlasFits = (w: number, h: number, max: number): boolean => w <= max && h <= max;
export const GAP = '\u00b7';
export const BASE: readonly string[] = [...Array.from({ length: 95 }, (_, i) => String.fromCharCode(32 + i)), GAP];
export const BASE_INDEX: ReadonlyMap<string, number> = new Map(BASE.map((c, i) => [c, i]));

/** Scripts whose clusters must stay together (shaping across clusters). */
export const WORD_MODE: ReadonlySet<string> = new Set([
  'Arabic', 'Hebrew', 'Syriac', 'N\u2019Ko', 'Thaana', 'Thai', 'Lao', 'Khmer', 'Myanmar', 'Tibetan', 'Javanese',
  // The letters hang from one unbroken line, which a cut between clusters would break.
  'Devanagari', 'Gurmukhi',
]);
const MAX_TILES = 4;

export function graphemes(text: string): string[] {
  try {
    return Array.from(new Intl.Segmenter(undefined, { granularity: 'grapheme' }).segment(text), (s) => s.segment);
  } catch {
    return Array.from(text);
  }
}

/**
 * Missing-glyph guard. A font stack without a script draws its "missing glyph" box (or nothing). Those probes are
 * code points no font covers; whatever the stack draws for them is the box. A name is unusable when it draws
 * nothing at all or when any of its characters draws exactly that box. `raster` returns a signature of the
 * pixels (width and ink hash) for a string in a fixed font stack.
 */
export const TOFU_PROBES: readonly string[] = ['\u{10FFFF}', '\uFFFF', '\u{F0000}'];

export function isMissingGlyph(text: string, raster: (t: string) => string, probes: readonly string[] = TOFU_PROBES): boolean {
  const blank = raster(' ');
  const boxes = new Set(probes.map(raster));
  boxes.delete(blank);
  if (raster(text) === blank) return true;
  return Array.from(text).some((ch) => boxes.has(raster(ch)));
}

/** Pixel signature of a string drawn at `fs` px: rounded width and an FNV-1a hash of the non-zero alpha. */
function signatureRaster(fs: number, family: string, lang: string): (t: string) => string {
  const cv = document.createElement('canvas');
  cv.width = Math.ceil(fs * 8);
  cv.height = Math.ceil(fs * 2);
  const g = cv.getContext('2d', { willReadFrequently: true });
  if (!g) throw new Error('2d canvas unavailable');
  const cache = new Map<string, string>();
  return (t) => {
    const hit = cache.get(t);
    if (hit !== undefined) return hit;
    g.clearRect(0, 0, cv.width, cv.height);
    g.font = `500 ${fs}px ${family}`;
    (g as unknown as { lang: string }).lang = lang;
    g.fillStyle = '#fff';
    g.textBaseline = 'alphabetic';
    g.fillText(t, Math.ceil(fs * 0.5), Math.ceil(fs * 1.4));
    const d = g.getImageData(0, 0, cv.width, cv.height).data;
    let h = 2166136261;
    for (let i = 3; i < d.length; i += 4) {
      h = Math.imul(h ^ (d[i] ?? 0), 16777619);
    }
    const sig = `${Math.round(g.measureText(t).width * 10)}:${h >>> 0}`;
    cache.set(t, sig);
    return sig;
  };
}

export type Unit = { readonly t: string; readonly tiles: number };

/** Split one name into units and say how many cell tiles each needs. `measure` returns the drawn width. */
export function planUnits(entry: Pick<LangEntry, 'text' | 'script'>, measure: (t: string) => number, cw: number): Unit[] {
  const parts = WORD_MODE.has(entry.script) ? [entry.text] : graphemes(entry.text);
  return parts.map((t) => {
    const w = measure(t);
    return { t, tiles: w > cw * 1.04 ? Math.min(MAX_TILES, Math.ceil(w / cw - 0.04)) : 1 };
  });
}

/** Cache key of everything that changes the atlas pixels. Resizing keeps the atlas when this is equal. */
export function atlasKey(p: { dpr: number; fontPx: number; lineHeight: number; langs: readonly Pick<LangEntry, 'code' | 'text'>[] }): string {
  return [p.dpr, p.fontPx, p.lineHeight, p.langs.map((l) => `${l.code}:${l.text}`).join(',')].join('|');
}

export type Script = LangEntry & {
  readonly units: readonly (Unit & { readonly id: number })[];
  readonly fam: string;
  /** Atlas ids of the tiles in reading order, then the gap dot. */
  readonly map: Uint16Array;
  col: readonly [number, number, number];
};

export type Atlas = {
  readonly key: string;
  readonly canvas: HTMLCanvasElement;
  readonly cw: number;
  readonly ch: number;
  readonly rows: number;
  readonly scripts: Script[];
  /** Codes left out of the drawing because this machine has no glyphs for them (they stay in the page's name list). */
  readonly dropped: string[];
};

export function makeAtlas(langs: readonly LangEntry[], dpr: number, fontPx: number, lineHeight: number): Atlas {
  const fs = Math.round(fontPx * dpr);
  const m = document.createElement('canvas').getContext('2d');
  if (!m) throw new Error('2d canvas unavailable');
  m.font = `${fs}px ${MONO}`;
  const cw = Math.ceil(m.measureText('M').width);
  const ch = Math.round(fs * lineHeight);
  let next = BASE.length;
  const rasters = new Map<string, (t: string) => string>();
  const usable = (n: LangEntry): boolean => {
    const fam = n.script === 'Latin' ? MONO : SANS;
    const key = `${fam}|${n.lang}`;
    let r = rasters.get(key);
    if (!r) rasters.set(key, (r = signatureRaster(fs, fam, n.lang)));
    return !isMissingGlyph(n.text, r);
  };
  const dropped: string[] = [];
  const kept = langs.filter((n) => {
    const ok = usable(n);
    if (!ok) dropped.push(n.code);
    return ok;
  });
  const scripts: Script[] = kept.map((n) => {
    const fam = n.script === 'Latin' ? MONO : SANS;
    m.font = `500 ${fs}px ${fam}`;
    (m as unknown as { lang: string }).lang = n.lang;
    const units = planUnits(n, (t) => m.measureText(t).width, cw).map((u) => {
      const id = next;
      next += u.tiles;
      return { ...u, id };
    });
    const ids: number[] = [];
    units.forEach((u) => {
      for (let k = 0; k < u.tiles; k++) ids.push(u.id + k);
    });
    ids.push(BASE_INDEX.get(GAP) ?? 0);
    return { ...n, units, fam, map: Uint16Array.from(ids), col: [255, 255, 255] };
  });
  const rows = Math.ceil(next / TCOLS);
  const canvas = document.createElement('canvas');
  canvas.width = cw * TCOLS;
  canvas.height = ch * rows;
  const g = canvas.getContext('2d');
  if (!g) throw new Error('2d canvas unavailable');
  g.font = `${fs}px ${MONO}`;
  g.textBaseline = 'alphabetic';
  g.textAlign = 'center';
  g.fillStyle = '#fff';
  BASE.forEach((c, i) => {
    const x = (i % TCOLS) * cw;
    const y = Math.floor(i / TCOLS) * ch;
    g.save();
    g.beginPath();
    g.rect(x, y, cw, ch);
    g.clip();
    g.fillText(c, x + Math.floor(cw / 2), y + Math.round(ch * 0.5 + fs * 0.34));
    g.restore();
  });
  // Each name unit is drawn whole into a scratch canvas, then cut into its tiles.
  const tmp = document.createElement('canvas');
  const tg = tmp.getContext('2d');
  if (!tg) throw new Error('2d canvas unavailable');
  for (const sc of scripts) {
    for (const u of sc.units) {
      tmp.width = u.tiles * cw;
      tmp.height = ch;
      tg.clearRect(0, 0, tmp.width, tmp.height);
      tg.font = `500 ${fs}px ${sc.fam}`;
      (tg as unknown as { lang: string }).lang = sc.lang;
      tg.fillStyle = '#fff';
      tg.textAlign = 'left';
      tg.textBaseline = 'alphabetic';
      const tm = tg.measureText(u.t);
      const asc = tm.actualBoundingBoxAscent || fs * 0.8;
      const dsc = tm.actualBoundingBoxDescent || fs * 0.2;
      const sx = Math.min(1, (u.tiles * cw * 0.94) / Math.max(1, tm.width));
      const sy = Math.min(1, (ch * 0.96) / (asc + dsc));
      const w = tm.width * sx;
      const base = (ch + (asc - dsc) * sy) / 2;
      tg.save();
      tg.translate((u.tiles * cw - w) / 2, base);
      tg.scale(sx, sy);
      tg.fillText(u.t, 0, 0);
      tg.restore();
      for (let k = 0; k < u.tiles; k++) {
        const id = u.id + k;
        g.drawImage(tmp, k * cw, 0, cw, ch, (id % TCOLS) * cw, Math.floor(id / TCOLS) * ch, cw, ch);
      }
    }
  }
  return { key: atlasKey({ dpr, fontPx, lineHeight, langs }), canvas, cw, ch, rows, scripts, dropped };
}
