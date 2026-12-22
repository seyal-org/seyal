// The word mask: the word is rasterised once, big and heavy, and each terminal cell takes the average
// alpha of the pixels under it. Cells above the threshold are "inside a letter". The sampling is a pure
// function of the alpha plane so it can be tested without a canvas.

export type Mask = {
  readonly cols: number;
  readonly rows: number;
  /** Coverage 0..1 per cell, row-major. */
  readonly cov: Float32Array;
  /** For each cell inside a letter: the column where its horizontal run starts (script offset). */
  readonly start: Int16Array;
};

export const MASK_THRESHOLD = 0.5;

/** `alpha` is a W*H plane (0..255). Cell (c, r) covers x in [floor(c*cw), floor((c+1)*cw)) and likewise for y. */
export function sampleCoverage(alpha: Uint8Array, W: number, H: number, cols: number, rows: number, cw: number, ch: number): Mask {
  const cov = new Float32Array(cols * rows);
  const start = new Int16Array(cols * rows);
  for (let r = 0; r < rows; r++) {
    const ys = Math.floor(r * ch);
    const ye = Math.min(H, Math.floor((r + 1) * ch));
    for (let c = 0; c < cols; c++) {
      const xs = Math.floor(c * cw);
      const xe = Math.min(W, Math.floor((c + 1) * cw));
      let sum = 0;
      let cnt = 0;
      for (let y = ys; y < ye; y++) for (let x = xs; x < xe; x++) {
        sum += alpha[y * W + x] ?? 0;
        cnt++;
      }
      cov[r * cols + c] = cnt ? sum / cnt / 255 : 0;
    }
  }
  for (let y = 0; y < rows; y++) {
    let s0 = 0;
    for (let x = 0; x < cols; x++) {
      const on = (cov[y * cols + x] ?? 0) > MASK_THRESHOLD;
      if (on && !(x > 0 && (cov[y * cols + x - 1] ?? 0) > MASK_THRESHOLD)) s0 = x;
      start[y * cols + x] = s0;
    }
  }
  return { cols, rows, cov, start };
}

/** Where the word sits: scale and offset so the glyph box fits `fill` of the width and the area below the prompt row. */
export function fitWord(
  W: number,
  areaTop: number,
  areaH: number,
  glyph: { left: number; width: number; ascent: number; height: number },
  fill = 0.9,
): { k: number; x: number; y: number } {
  const k = Math.min((W * fill) / glyph.width, areaH / glyph.height);
  return {
    k,
    x: (W - glyph.width * k) / 2 + glyph.left * k,
    y: areaTop + (areaH - glyph.height * k) / 2 + glyph.ascent * k,
  };
}

/** Ink bounds of an alpha plane: the smallest box that holds every pixel above zero, or null when empty. */
export function inkBounds(alpha: Uint8Array, W: number, H: number): { x0: number; y0: number; x1: number; y1: number } | null {
  let x0 = W;
  let y0 = H;
  let x1 = -1;
  let y1 = -1;
  for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) {
    if ((alpha[y * W + x] ?? 0) === 0) continue;
    if (x < x0) x0 = x;
    if (x > x1) x1 = x;
    if (y < y0) y0 = y;
    if (y > y1) y1 = y;
  }
  return x1 < 0 ? null : { x0, y0, x1: x1 + 1, y1: y1 + 1 };
}

const PROBE = { w: 1400, h: 420, x: 100, y: 300 } as const;

/** Measure the drawn ink of the word at the 200 px reference size. measureText bounds are not used: with a
 *  negative letterSpacing they under-report the width, so the word overflowed on narrow windows. */
function measureGlyph(text: string, sans: string, letterSpacing: number, stroke: number): { left: number; width: number; ascent: number; height: number } {
  const cv = document.createElement('canvas');
  cv.width = PROBE.w;
  cv.height = PROBE.h;
  const g = cv.getContext('2d', { willReadFrequently: true });
  if (!g) throw new Error('2d canvas unavailable');
  g.fillStyle = '#fff';
  g.strokeStyle = '#fff';
  g.lineJoin = 'round';
  g.lineWidth = stroke;
  g.font = `900 200px ${sans}`;
  if ('letterSpacing' in g) g.letterSpacing = `${letterSpacing}px`;
  g.strokeText(text, PROBE.x, PROBE.y);
  g.fillText(text, PROBE.x, PROBE.y);
  const px = g.getImageData(0, 0, PROBE.w, PROBE.h).data;
  const alpha = new Uint8Array(PROBE.w * PROBE.h);
  for (let i = 0; i < alpha.length; i++) alpha[i] = px[i * 4 + 3] ?? 0;
  const b = inkBounds(alpha, PROBE.w, PROBE.h);
  if (!b) throw new Error('word did not render');
  return { left: PROBE.x - b.x0, width: b.x1 - b.x0, ascent: PROBE.y - b.y0, height: b.y1 - b.y0 };
}

/** Rasterise `text` heavy (900) and sample it per cell. Needs a DOM canvas. */
export type MaskFace = { fill: number; letterSpacing: number; stroke: number };

export function makeMask(cols: number, rows: number, cw: number, ch: number, text: string, top: number, sans: string, face: MaskFace = { fill: 0.9, letterSpacing: -4, stroke: 6 }): Mask {
  const W = Math.round(cols * cw);
  const H = Math.round(rows * ch);
  const cv = document.createElement('canvas');
  cv.width = W;
  cv.height = H;
  const g = cv.getContext('2d', { willReadFrequently: true });
  if (!g) throw new Error('2d canvas unavailable');
  g.fillStyle = '#fff';
  g.strokeStyle = '#fff';
  g.lineJoin = 'round';
  g.font = `900 200px ${sans}`;
  if ('letterSpacing' in g) g.letterSpacing = `${face.letterSpacing}px`;
  g.lineWidth = face.stroke;
  const glyph = measureGlyph(text, sans, face.letterSpacing, face.stroke);
  const areaTop = top * ch;
  const fit = fitWord(W, areaTop, H - areaTop - ch * 1.6, glyph, face.fill);
  g.setTransform(fit.k, 0, 0, fit.k, fit.x, fit.y);
  g.strokeText(text, 0, 0);
  g.fillText(text, 0, 0);
  g.setTransform(1, 0, 0, 1, 0, 0);
  const px = g.getImageData(0, 0, W, H).data;
  const alpha = new Uint8Array(W * H);
  for (let i = 0; i < alpha.length; i++) alpha[i] = px[i * 4 + 3] ?? 0;
  return sampleCoverage(alpha, W, H, cols, rows, cw, ch);
}
