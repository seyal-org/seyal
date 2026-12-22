// Which layer the hero shows. `fallback` is the server-rendered static word (no WebGL2, context lost, or the
// chunk failed to load); `still` draws the final frame once and never animates; `live` runs the intro and
// the pointer shimmer. Pure so it can be tested.
export type HeroMode = 'fallback' | 'still' | 'live';

export function decideMode(input: { webgl2: boolean; motion: 'on' | 'off'; lost: boolean }): HeroMode {
  if (!input.webgl2 || input.lost) return 'fallback';
  return input.motion === 'off' ? 'still' : 'live';
}

/** How the hero is drawn for a viewport. Phones get a fine grid and silhouette mode. */
export type HeroProfile = {
  /** Cell font size in CSS px (the cell is about 0.6 of it wide). */
  readonly fontPx: number;
  /** Solid tinted letter cells with micro glyphs, and a sparse dim backdrop. */
  readonly silhouette: boolean;
  /** Share of the window width the word fills. */
  readonly fill: number;
  /** Mask face: letter spacing and extra stroke, in units of the 200 px reference size. */
  readonly letterSpacing: number;
  readonly stroke: number;
  /** Pointer light radius in cells. */
  readonly radius: number;
};

/** Breakpoints. Hero.module.css repeats these two numbers in its media queries (a test keeps them equal). */
export const PHONE_MAX_WIDTH = 600;
export const TABLET_MAX_WIDTH = 820;

export function heroProfile(width: number, height: number, coarse: boolean): HeroProfile {
  const phone = width <= PHONE_MAX_WIDTH || (coarse && height <= 500);
  if (phone) return { fontPx: 7, silhouette: true, fill: 0.96, letterSpacing: 1, stroke: 2, radius: 10 };
  if (width <= TABLET_MAX_WIDTH) return { fontPx: 10, silhouette: false, fill: 0.93, letterSpacing: -4, stroke: 6, radius: 6 };
  return { fontPx: 13, silhouette: false, fill: 0.9, letterSpacing: -4, stroke: 6, radius: 8 };
}

/** DPR cap: 2 on desktop, 1.5 on coarse pointers. */
export const dprCap = (coarse: boolean): number => (coarse ? 1.5 : 2);
