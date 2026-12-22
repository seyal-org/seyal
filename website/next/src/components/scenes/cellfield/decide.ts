// Which layer the hero shows. `fallback` is the server-rendered static word (no WebGL2, context lost, or the
// chunk failed to load); `still` draws the final frame once and never animates; `live` runs the intro and
// the pointer shimmer. Pure so it can be tested.
export type HeroMode = 'fallback' | 'still' | 'live';

export function decideMode(input: { webgl2: boolean; motion: 'on' | 'off'; lost: boolean }): HeroMode {
  if (!input.webgl2 || input.lost) return 'fallback';
  return input.motion === 'off' ? 'still' : 'live';
}

/** Cell font size in CSS px: finer cells on small screens. */
export const cellFontPx = (viewportWidth: number): number => (viewportWidth <= 820 ? 10 : 13);

/** DPR cap: 2 on desktop, 1.5 on coarse pointers. */
export const dprCap = (coarse: boolean): number => (coarse ? 1.5 : 2);

/** Share of the window width the word fills: a little more on phones, where the word is a single short line. */
export const wordFill = (mobile: boolean): number => (mobile ? 0.93 : 0.9);
