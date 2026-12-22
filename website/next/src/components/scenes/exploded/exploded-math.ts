// Pure maths of the exploded view (ported from the approved prototype): at progress P (0 to 1) the window's planes
// lift apart (e1), the window rises off the service layers (e2) and then closes, leaving them (e3).
export const clamp = (v: number, a = 0, b = 1): number => Math.min(b, Math.max(a, v));
export const ease = (t: number): number => t * t * (3 - 2 * t);
const lerp = (a: number, b: number, t: number): number => a + (b - a) * t;

/** The five parts of the window, as rectangles of the 2200 by 1237 capture, with how far each lifts apart. */
export type Layer = { id: string; name: string; r: { x: number; y: number; w: number; h: number }; dz: number; dx: number; dy: number };
export const CAPTURE = { w: 2200, h: 1237 } as const;
export const LAYERS: readonly Layer[] = [
  { id: 'title', name: 'Title bar', r: { x: 0, y: 0, w: 2200, h: 96 }, dz: 340, dx: 0, dy: -70 },
  { id: 'panel', name: 'Side panel', r: { x: 1653, y: 93, w: 533, h: 1135 }, dz: 230, dx: 90, dy: 0 },
  { id: 'tabs', name: 'Tabs', r: { x: 0, y: 96, w: 442, h: 700 }, dz: 130, dx: -70, dy: 0 },
  { id: 'procs', name: 'Processes', r: { x: 0, y: 800, w: 442, h: 437 }, dz: 60, dx: -100, dy: 50 },
  { id: 'pane', name: 'Pane', r: { x: 446, y: 100, w: 1192, h: 1120 }, dz: 0, dx: 0, dy: 0 },
];

export type Frame = {
  cam: string;
  wgrpZ: number;
  wgrpOpacity: number;
  /** Per layer: the translate3d offset in px. */
  planes: { x: number; y: number; z: number }[];
  /** Per slab (0 is the lowest): opacity and translate. */
  slabs: { opacity: number; z: number; y: number }[];
  ghostOpacity: number;
  step: 0 | 1 | 2;
};

/** `u` is the deck width in px divided by 1000 (so the numbers scale with the scene). */
export function frame(P: number, u: number, narrow: boolean): Frame {
  const e1 = ease(clamp((P - 0.04) / 0.22));
  const e2 = ease(clamp((P - 0.3) / 0.26));
  const e3 = ease(clamp((P - 0.72) / 0.2));
  const xf = e1 * (1 - 0.93 * e2);
  const rx = lerp(lerp(0, 56, e1), 47, e2);
  const rz = lerp(lerp(0, -36, e1), -16, e2);
  const sc = (narrow ? 0.94 : 1) - e1 * 0.1 - e2 * 0.06;
  const lift = (440 * e2 + 90 * e3) * u;
  const zs = [-300, -70];
  return {
    cam: `translate3d(0, ${e2 * (narrow ? 30 : 60)}px, 0) scale(${sc}) rotateX(${rx}deg) rotateZ(${rz}deg)`,
    wgrpZ: lift,
    wgrpOpacity: 1 - 0.97 * e3,
    planes: LAYERS.map((L) => ({ x: L.dx * xf * u, y: L.dy * xf * u, z: L.dz * xf * u })),
    slabs: zs.map((z, i) => {
      const f = ease(clamp((e2 - i * 0.12) / 0.76));
      return { opacity: f, z: lerp(-40, z, f) * u, y: (1 - f) * 40 * u };
    }),
    ghostOpacity: clamp((e3 - 0.45) / 0.4),
    step: P < 0.27 ? 0 : P < 0.68 ? 1 : 2,
  };
}

/** Progress of a pinned section: `top` and `height` are the section's, `pinTop` and `pinH` the sticky stage's. */
export function pinnedProgress(top: number, height: number, pinTop: number, pinH: number): number {
  return clamp((pinTop - top) / Math.max(1, height - pinH));
}

/** Not pinned (phones): the scene plays as the panel, whose top is `top` px from the viewport top, crosses the screen. */
export function unpinnedProgress(top: number, vh: number): number {
  return clamp((vh * 0.95 - top) / (vh * 0.8));
}
