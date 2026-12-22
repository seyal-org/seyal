// The hero scene, painted into a CPU cell buffer (glyph id, foreground, background per cell). Pure: no DOM,
// no GL, so it is unit tested. The renderer uploads the buffer as three small textures.
import { BASE_INDEX, type Script } from './atlas';
import { C, HUES, hash, mix, segment01, type Rgb } from './palette';
import { MASK_THRESHOLD, type Mask } from './mask';

export class Buf {
  readonly n: number;
  readonly g: Uint16Array;
  readonly fg: Uint8Array;
  readonly bg: Uint8Array;
  constructor(
    readonly c: number,
    readonly r: number,
  ) {
    this.n = c * r;
    this.g = new Uint16Array(this.n);
    this.fg = new Uint8Array(this.n * 4);
    this.bg = new Uint8Array(this.n * 4);
  }
  set(x: number, y: number, ch: string | number | null, fg: Rgb | null, bg?: Rgb | null): void {
    x |= 0;
    y |= 0;
    if (x < 0 || y < 0 || x >= this.c || y >= this.r) return;
    const i = y * this.c + x;
    const j = i * 4;
    if (ch !== null) this.g[i] = typeof ch === 'number' ? ch : (BASE_INDEX.get(ch) ?? BASE_INDEX.get('?') ?? 0);
    if (fg) {
      this.fg[j] = fg[0];
      this.fg[j + 1] = fg[1];
      this.fg[j + 2] = fg[2];
      this.fg[j + 3] = 255;
    }
    if (bg) {
      this.bg[j] = bg[0];
      this.bg[j + 1] = bg[1];
      this.bg[j + 2] = bg[2];
      this.bg[j + 3] = 255;
    }
  }
  fill(bg: Rgb): void {
    for (let i = 0; i < this.n; i++) {
      this.g[i] = 0;
      this.fg[i * 4 + 3] = 0;
      this.bg[i * 4] = bg[0];
      this.bg[i * 4 + 1] = bg[1];
      this.bg[i * 4 + 2] = bg[2];
      this.bg[i * 4 + 3] = 255;
    }
  }
}

/** Colour of each script: Tamil (where the name comes from) amber, the others cycle through the blue/green hues. */
export function tint(scripts: Script[]): void {
  scripts.forEach((sc, i) => {
    sc.col = sc.origin ? ([C.amber[0], C.amber[1], C.amber[2]] as const) : (HUES[i % 4] as Rgb as [number, number, number]);
  });
}

/** Tamil first, then the rest in list order. */
export const scriptOrder = (scripts: readonly Script[]): number[] => {
  const t = scripts.findIndex((s) => s.origin);
  return [t, ...scripts.map((_, i) => i).filter((i) => i !== t)].filter((i) => i >= 0);
};

export type HeroInput = {
  mask: Mask;
  scripts: readonly Script[];
  order: readonly number[];
  /** CSS pixel size of one cell. */
  cw: number;
  ch: number;
  /** Pointer light radius in cells. */
  radius: number;
  /** Phones: solid tinted letter blocks, micro glyphs, sparse dim backdrop. */
  silhouette: boolean;
  /** Pointer cell inside the hero, or null. */
  hp: readonly [number, number] | null;
  /** Counter that moves the shimmer when the pointer enters a new cell. */
  tick: number;
};

export type HeroResult = { hovered: Script | null };

export const PROMPT = '$ seyal';

/** `q` is the intro progress 0..1 (1 is the final frame). */
export function paintHero(b: Buf, q: number, X: HeroInput): HeroResult {
  const { mask: M, scripts: S, order, hp } = X;
  const n = S.length;
  const cols = b.c;
  const rows = b.r;
  b.fill(C.panel);
  if (n === 0) return { hovered: null };
  // Texture only: a sparse, dim, static field of the name behind the word. No glow.
  const sil = X.silhouette;
  const dimFg = mix(C.panel, C.t2, sil ? 0.07 : 0.13);
  const density = sil ? 0.1 : 0.5;
  for (let y = 1; y < rows; y++) {
    const sc = S[Math.floor(hash(y, 5, 11) * n) % n];
    const off = Math.floor(hash(y, 9, 1) * 60);
    if (!sc) continue;
    for (let x = 0; x < cols; x++) if (hash(x, y, 4) < density) b.set(x, y, sc.map[(x + off) % sc.map.length] ?? 0, dimFg, null);
  }
  const typed = Math.floor(segment01(q, 0.02, 0.12) * PROMPT.length);
  for (let i = 0; i < typed; i++) b.set(1 + i, 0, PROMPT[i] ?? ' ', C.t1, C.panel);
  if (segment01(q, 0.02, 0.12) >= 1) b.set(2 + PROMPT.length, 0, ' ', null, C.t1);
  const lead = segment01(q, 0.12, 1) * 1.08;
  const R = X.radius;
  let hovered: Script | null = null;
  const on = (x: number, y: number) => x >= 0 && y >= 0 && x < cols && y < rows && (M.cov[y * cols + x] ?? 0) > MASK_THRESHOLD;
  for (let y = 0; y < rows; y++) {
    for (let x = 0; x < cols; x++) {
      const idx = y * cols + x;
      if ((M.cov[idx] ?? 0) <= MASK_THRESHOLD) continue;
      const d = lead - x / cols;
      if (d < 0) continue;
      let hot = 0;
      let dd = 99;
      if (hp) {
        dd = Math.hypot(((x - hp[0]) * X.cw) / X.ch, y - hp[1]);
        if (dd < R) hot = 1 - dd / R;
      }
      const start = M.start[idx] ?? 0;
      let si = (y * 3 + start * 7) % n;
      if (d < 0.12) si = (si + Math.floor((1 - d / 0.12) * 6) * 5) % n;
      if (hot > 0) si = (si + (X.tick | 0) * 2 + Math.floor(dd)) % n;
      const sc = S[order[si] ?? 0];
      if (!sc) continue;
      if (hp && x === hp[0] && y === hp[1]) hovered = sc;
      const edge = !(on(x - 1, y) && on(x + 1, y) && on(x, y - 1) && on(x, y + 1));
      const body = mix(mix(C.panel, C.acc, (sil ? 0.7 : 0.46) + hot * 0.12), sc.col, 0.22 + (sc.origin ? 0.12 : 0));
      const bg = edge ? mix(body, C.t1, sil ? 0.5 : 0.3) : body;
      // Silhouette: the glyph is only a hint a little lighter than the block, so the letter shape stays the signal.
      const fg = sil ? mix(body, C.t1, 0.28 + hot * 0.5) : mix(mix(sc.col, C.t1, 0.72), C.t1, hot * 0.6);
      b.set(x, y, sc.map[(x - start + y * 3) % sc.map.length] ?? 0, fg, bg);
    }
  }
  return { hovered };
}
