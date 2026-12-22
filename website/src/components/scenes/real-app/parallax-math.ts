// Pure maths for the screenshot parallax.
/** How far (px) a slot centred at `centerY` sits from the middle of a viewport `vh` tall, as -1 (below) .. 1 (above). */
export function viewportProgress(centerY: number, vh: number): number {
  if (vh <= 0) return 0;
  return Math.min(1, Math.max(-1, (vh / 2 - centerY) / vh));
}

/** Vertical offset in px: a deeper layer (larger `depth`) moves further against the scroll. Zero when centred. */
export function parallaxOffset(centerY: number, vh: number, depth: number): number {
  return Math.round(viewportProgress(centerY, vh) * depth * 10) / 10;
}
