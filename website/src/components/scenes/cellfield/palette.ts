// Colours of the hero terminal window. It always shows the Graphite (dark) terminal palette, in both page
// themes, the way a real terminal window keeps its own colours. Values match docs/design/design-system.md.
export type Rgb = readonly [number, number, number];

export const C = {
  panel: [22, 23, 27] as Rgb,
  t2: [168, 169, 177] as Rgb,
  t1: [236, 236, 240] as Rgb,
  blue: [130, 166, 255] as Rgb,
  acc: [75, 130, 255] as Rgb,
  amber: [255, 178, 70] as Rgb,
  green: [95, 208, 122] as Rgb,
};

export const HUES: readonly Rgb[] = [C.blue, C.green, [196, 214, 255], C.acc];

export const mix = (a: Rgb, b: Rgb, t: number): Rgb => [
  a[0] + (b[0] - a[0]) * t,
  a[1] + (b[1] - a[1]) * t,
  a[2] + (b[2] - a[2]) * t,
];
export const clamp = (v: number, a = 0, b = 1) => Math.min(b, Math.max(a, v));
export const segment01 = (q: number, a: number, b: number) => clamp((q - a) / (b - a));

/** Deterministic hash in 0..1 for the sparse backdrop texture. */
export function hash(x: number, y: number, z: number): number {
  let h = (x * 374761393 + y * 668265263 + z * 2147483647) | 0;
  h = Math.imul(h ^ (h >>> 13), 1274126177);
  return ((h ^ (h >>> 16)) >>> 0) / 4294967295;
}
