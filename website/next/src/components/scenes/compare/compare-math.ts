// Pure helpers for the before/after slider. `f` is the share of the width that shows "Before" (0 to 1).
export const clamp01 = (v: number): number => Math.min(1, Math.max(0, v));

/** Divider position for a pointer at `clientX` over a box starting at `left` with `width` pixels. */
export function fractionFromPointer(clientX: number, left: number, width: number): number {
  return width > 0 ? clamp01((clientX - left) / width) : 0.5;
}

const STEPS: Readonly<Record<string, number>> = {
  ArrowLeft: -0.05,
  ArrowDown: -0.05,
  ArrowRight: 0.05,
  ArrowUp: 0.05,
  PageDown: -0.2,
  PageUp: 0.2,
};

/** New divider position for a key, or null when the key is not one the slider handles. */
export function fractionForKey(key: string, f: number): number | null {
  if (key === 'Home') return 0;
  if (key === 'End') return 1;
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
/** Which button reads as pressed: only when the divider rests at an end. */
export function pressedSide(f: number): Side | null {
  const v = percent(f);
  return v >= 99 ? 'before' : v <= 1 ? 'after' : null;
}

export const easeInOut = (t: number): number => t * t * (3 - 2 * t);
export const TOGGLE_MS = 900;
