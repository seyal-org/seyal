// Pure helpers for the before/after slider. `f` is the share of the width that shows "Before" (0 to 1).
export const clamp01 = (v: number): number => Math.min(1, Math.max(0, v));

/** The native range input runs 0 to RANGE, so a pointer drag moves the divider about a pixel at a time. */
export const RANGE = 1000;
export const toValue = (f: number): number => Math.round(clamp01(f) * RANGE);
export const fromValue = (v: number): number => clamp01(v / RANGE);

const STEPS: Readonly<Record<string, number>> = {
  ArrowLeft: -0.05,
  ArrowDown: -0.05,
  ArrowRight: 0.05,
  ArrowUp: 0.05,
  PageDown: -0.2,
  PageUp: 0.2,
};

/** Position for an arrow or page key (5 and 20 percent). Home and End are left to the native input. */
export function fractionForKey(key: string, f: number): number | null {
  const step = STEPS[key];
  return step === undefined ? null : clamp01(f + step);
}

export const percent = (f: number): number => Math.round(clamp01(f) * 100);

export function valueText(f: number): string {
  const v = percent(f);
  if (v >= 99) return 'Before: a plain terminal';
  if (v <= 1) return 'After: Seyal';
  return `${v} percent plain terminal, ${100 - v} percent Seyal`;
}

export type Side = 'before' | 'after';
/** Which option reads as chosen: only when the divider rests at an end. */
export function pressedSide(f: number): Side | null {
  const v = percent(f);
  return v >= 99 ? 'before' : v <= 1 ? 'after' : null;
}

export const easeInOut = (t: number): number => (t < 0.5 ? 4 * t * t * t : 1 - (-2 * t + 2) ** 3 / 2);
export const TOGGLE_MS = 750;
