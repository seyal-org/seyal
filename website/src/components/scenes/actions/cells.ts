// Cell buffer and the "routes" scene for the Everything-is-an-action section, ported from the approved
// GPU cell-field prototype (the earlier animation): three callers converge on one action registry, a packet of
// light runs down the chosen route and the result terminal flashes. Pure, no DOM, so it is unit tested.
import { CALLERS, REGISTRY_LABEL, SAMPLE_ACTIONS, SAMPLE_COMMAND } from '@site/actions-sample.ts';

export type RGB = readonly [number, number, number];

/** Graphite terminal palette. The panel keeps it in both page themes, like the hero window. */
export const C = {
  bg: [15, 16, 19],
  panel: [22, 23, 27],
  ruler: [58, 61, 72],
  dim: [110, 114, 128],
  t2: [168, 169, 177],
  t1: [236, 236, 240],
  blue: [130, 166, 255],
  acc: [75, 130, 255],
  wm: [22, 33, 66],
} as const satisfies Record<string, RGB>;

/** Characters the atlas holds. Box drawing and blocks are drawn procedurally (see gl.ts). */
export const GL_CHARS =
  ' !"#$%&\'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~●○▌█░▒▓─│┌┐└┘├┤┬┴┼▪·→…';
export const GLYPHS: readonly string[] = Array.from(GL_CHARS);
const GIDX = new Map(GLYPHS.map((c, i) => [c, i]));
const QUESTION = GIDX.get('?') ?? 0;

export const mix = (a: RGB, b: RGB, t: number): RGB => [
  a[0] + (b[0] - a[0]) * t,
  a[1] + (b[1] - a[1]) * t,
  a[2] + (b[2] - a[2]) * t,
];
export const clamp = (v: number, a = 0, b = 1): number => Math.min(b, Math.max(a, v));
const seg = (q: number, a: number, b: number): number => clamp((q - a) / (b - a));
export const ease = (t: number): number => t * t * (3 - 2 * t);
const hash = (x: number, y: number, z: number): number => {
  let h = (x * 374761393 + y * 668265263 + z * 2147483647) | 0;
  h = Math.imul(h ^ (h >>> 13), 1274126177);
  return ((h ^ (h >>> 16)) >>> 0) / 4294967295;
};

export class Buf {
  readonly g: Uint8Array;
  readonly fg: Uint8Array;
  readonly bg: Uint8Array;
  readonly n: number;
  constructor(
    readonly c: number,
    readonly r: number,
  ) {
    this.n = c * r;
    this.g = new Uint8Array(this.n);
    this.fg = new Uint8Array(this.n * 4);
    this.bg = new Uint8Array(this.n * 4);
  }
  reset(ruler = true): void {
    for (let i = 0; i < this.n; i++) {
      this.g[i] = 0;
      this.fg[i * 4 + 3] = 0;
      this.bg[i * 4] = C.bg[0];
      this.bg[i * 4 + 1] = C.bg[1];
      this.bg[i * 4 + 2] = C.bg[2];
      this.bg[i * 4 + 3] = 255;
    }
    if (ruler) {
      // A small shell prompt (>_) marks the grid.
      for (let y = 1; y < this.r; y += 4) {
        for (let x = 1; x < this.c; x += 8) {
          this.set(x, y, '>', C.ruler);
          this.set(x + 1, y, '_', C.ruler);
        }
      }
    }
  }
  set(x: number, y: number, ch: string | null, fg?: RGB | null, bg?: RGB | null, glow = 0): void {
    x |= 0;
    y |= 0;
    if (x < 0 || y < 0 || x >= this.c || y >= this.r) return;
    const i = y * this.c + x;
    const j = i * 4;
    if (ch != null) this.g[i] = GIDX.get(ch) ?? QUESTION;
    if (fg) {
      this.fg[j] = fg[0];
      this.fg[j + 1] = fg[1];
      this.fg[j + 2] = fg[2];
      this.fg[j + 3] = glow * 255;
    }
    if (bg) {
      this.bg[j] = bg[0];
      this.bg[j + 1] = bg[1];
      this.bg[j + 2] = bg[2];
      this.bg[j + 3] = 255;
    }
  }
  text(x: number, y: number, s: string, fg: RGB, bg?: RGB | null, glow = 0): void {
    let i = 0;
    for (const ch of s) this.set(x + i++, y, ch, fg, bg, glow);
  }
  clear(x: number, y: number, w: number, h: number, bg: RGB): void {
    for (let j = 0; j < h; j++) for (let i = 0; i < w; i++) this.set(x + i, y + j, ' ', C.t2, bg);
  }
  box(x: number, y: number, w: number, h: number, col: RGB, bg?: RGB | null, glow = 0): void {
    if (w < 2 || h < 2) return;
    if (bg) this.clear(x, y, w, h, bg);
    for (let i = 1; i < w - 1; i++) {
      this.set(x + i, y, '─', col, null, glow);
      this.set(x + i, y + h - 1, '─', col, null, glow);
    }
    for (let j = 1; j < h - 1; j++) {
      this.set(x, y + j, '│', col, null, glow);
      this.set(x + w - 1, y + j, '│', col, null, glow);
    }
    this.set(x, y, '┌', col, null, glow);
    this.set(x + w - 1, y, '┐', col, null, glow);
    this.set(x, y + h - 1, '└', col, null, glow);
    this.set(x + w - 1, y + h - 1, '┘', col, null, glow);
  }
  typed(x: number, y: number, s: string, t: number, fg: RGB, bg: RGB, glow = 0): void {
    const n = Math.floor(t * s.length);
    this.text(x, y, s.slice(0, n), fg, bg, glow);
    if (t > 0 && t < 1) this.set(x + n, y, ' ', null, C.t1);
  }
  copyCell(src: Buf, i: number): void {
    this.g[i] = src.g[i] ?? 0;
    for (let k = 0; k < 4; k++) {
      this.fg[i * 4 + k] = src.fg[i * 4 + k] ?? 0;
      this.bg[i * 4 + k] = src.bg[i * 4 + k] ?? 0;
    }
  }
}

export type Region = { x: number; y: number; w: number; h: number };
export type Layout = { cols: number; rows: number; cw: number; ch: number; R: Region };

/** The scene at progress q (0 to 1). Region R is where it may draw. */
export function routes(b: Buf, q: number, X: Layout): void {
  const R = X.R;
  const W = Math.min(R.w, 62);
  const x0 = R.x + Math.floor((R.w - W) / 2);
  const y0 = R.y + Math.max(0, Math.floor((R.h - 19) / 2));
  const bw = Math.floor((W - 4) / 3);
  const names = CALLERS.map((c) => c.label);
  const cxs = names.map((_, i) => x0 + i * (bw + 2) + Math.floor(bw / 2));
  const mid = cxs[1] ?? x0;
  const rt = y0 + 11;
  const ap = seg(q, 0.42, 0.56);
  const ph = seg(q, 0.6, 0.96);
  const act = ph > 0 ? Math.min(2, Math.floor(ph * 3)) : -1;
  const lf = ph > 0 ? (ph * 3) % 1 : 0;
  // the result terminal
  b.box(x0, rt, W, 6, C.dim, C.panel);
  b.typed(x0 + 2, rt + 1, `$ ${SAMPLE_COMMAND}`, seg(q, 0.02, 0.24), C.t1, C.panel);
  const flash = ph > 0 ? Math.max(0, 1 - Math.abs(lf - 0.95) * 8) * (ph < 1 ? 1 : 0) : 0;
  SAMPLE_ACTIONS.forEach((s, i) => {
    const t = seg(q, 0.26 + i * 0.05, 0.34 + i * 0.05);
    b.text(x0 + 2, rt + 2 + i, s.slice(0, Math.ceil(t * s.length)), mix(C.t2, C.blue, Math.max(0, flash)), C.panel, flash * 0.9);
  });
  if (ap <= 0) return;
  names.forEach((n, i) => {
    const bx = x0 + i * (bw + 2);
    const on = act === i;
    b.box(bx, y0, bw, 3, on ? C.blue : C.dim, C.panel, on ? 0.8 : 0);
    b.text(bx + Math.floor((bw - n.length) / 2), y0 + 1, n, on ? C.t1 : C.t2, C.panel);
  });
  const ln = C.dim;
  cxs.forEach((c) => b.set(c, y0 + 3, '│', ln));
  const left = cxs[0] ?? x0;
  const right = cxs[2] ?? x0;
  for (let c = left; c <= right; c++) b.set(c, y0 + 4, '─', ln);
  b.set(left, y0 + 4, '└', ln);
  b.set(right, y0 + 4, '┘', ln);
  b.set(mid, y0 + 4, '┴', ln);
  b.set(mid, y0 + 5, '│', ln);
  b.box(mid - 9, y0 + 6, 19, 3, C.acc, C.panel, ph > 0 ? 0.4 : 0);
  b.text(mid - 7, y0 + 7, REGISTRY_LABEL, C.t1, C.panel);
  b.set(mid, y0 + 9, '│', ln);
  b.set(mid, y0 + 10, '│', ln);
  b.set(mid, rt, '┬', ln);
  if (act >= 0 && ph < 1) {
    const c = cxs[act] ?? mid;
    const path: [number, number][] = [
      [c, y0 + 3],
      [c, y0 + 4],
    ];
    const step = c < mid ? 1 : -1;
    for (let px = c; px !== mid; px += step) path.push([px + step, y0 + 4]);
    path.push([mid, y0 + 5], [mid, y0 + 6], [mid, y0 + 8], [mid, y0 + 9], [mid, y0 + 10]);
    const k = Math.min(path.length - 1, Math.floor(lf * 1.1 * path.length));
    for (let t = 0; t < 3; t++) {
      const p = path[k - t];
      if (p) b.set(p[0], p[1], t ? '·' : '●', C.blue, null, 1 - t * 0.3);
    }
  }
}

/** The diagonal cell reflow between two buffers (r from 0 to 1): the 01<>/= sweep of the prototype. */
export function compose(out: Buf, a: Buf, b: Buf, r: number, X: Layout): void {
  const fw = 0.07;
  const norm = out.c * X.cw + out.r * X.ch;
  const sweep = '01<>/=+-';
  for (let y = 0; y < out.r; y++) {
    for (let x = 0; x < out.c; x++) {
      const i = y * out.c + x;
      const key = (x * X.cw + y * X.ch) / norm;
      const s = r * (1 + fw) - key;
      if (s >= fw) out.copyCell(b, i);
      else if (s <= 0) out.copyCell(a, i);
      else {
        out.copyCell(b, i);
        const f = s / fw;
        if (hash(x, y, 3) < 1 - f * 0.6) {
          out.set(x, y, sweep[Math.floor(hash(x, y, Math.floor(r * 30)) * 8)] ?? '+', mix(C.blue, C.t1, f), mix(C.bg, C.wm, 1 - f), 1 - f * 0.5);
        }
      }
    }
  }
}

/**
 * Where the scene may draw. Wide screens: the right 55 percent of the full-bleed field, the headline on the left
 * (as in the prototype). Phones: the whole field, which is its own block above the words.
 */
export function region(cols: number, rows: number, wide = false, padCells = 2): Region {
  if (!wide) return { x: 1, y: 1, w: Math.max(1, cols - 2), h: Math.max(1, rows - 2) };
  const x = Math.floor(cols * 0.45);
  return { x, y: 1, w: Math.max(1, cols - x - Math.max(2, padCells - 1)), h: Math.max(1, rows - 4) };
}

/** Progress of the reflow (r) and of the scene (q) for a section whose top is `top` px from the viewport top. */
export function progress(top: number, height: number, vh: number): { r: number; q: number } {
  const r = ease(clamp((vh - top) / (vh * 0.75)));
  const q = clamp(-top / Math.max(1, height - vh) / 0.85);
  return { r, q };
}

/** Not pinned (phones): the scene plays as the panel, whose top is `top` px from the viewport top, crosses the screen. */
export function unpinnedProgress(top: number, vh: number): { r: number; q: number } {
  return { r: ease(clamp((vh - top) / (vh * 0.3))), q: clamp((vh * 0.95 - top) / (vh * 0.8)) };
}
