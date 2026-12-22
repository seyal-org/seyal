import { describe, expect, it } from 'vitest';
import { CAPTURE, LAYERS, frame, pinnedProgress, unpinnedProgress } from '@/components/scenes/exploded/exploded-math';

describe('exploded view maths', () => {
  it('cuts the five parts of the window from inside the capture', () => {
    expect(LAYERS.map((l) => l.id)).toEqual(['title', 'panel', 'tabs', 'procs', 'pane']);
    for (const { r } of LAYERS) {
      expect(r.x).toBeGreaterThanOrEqual(0);
      expect(r.y).toBeGreaterThanOrEqual(0);
      expect(r.x + r.w).toBeLessThanOrEqual(CAPTURE.w);
      expect(r.y + r.h).toBeLessThanOrEqual(CAPTURE.h);
    }
  });

  it('starts assembled, explodes, lifts the window off the layers, then closes it', () => {
    const start = frame(0, 1, false);
    expect(start.planes.every((p) => p.x === 0 && p.y === 0 && p.z === 0)).toBe(true);
    expect(start.slabs.every((s) => s.opacity === 0)).toBe(true);
    expect(start.ghostOpacity).toBe(0);
    expect(start.wgrpOpacity).toBe(1);
    expect(start.step).toBe(0);

    const mid = frame(0.27, 1, false);
    expect(mid.planes.some((p) => p.z > 0)).toBe(true);

    const lifted = frame(0.6, 1, false);
    expect(lifted.wgrpZ).toBeGreaterThan(400);
    expect(lifted.slabs.every((s) => s.opacity > 0.9)).toBe(true);
    expect(lifted.step).toBe(1);

    const end = frame(1, 1, false);
    expect(end.step).toBe(2);
    expect(end.wgrpOpacity).toBeLessThan(0.05);
    expect(end.ghostOpacity).toBe(1);
    expect(end.slabs.every((s) => s.opacity === 1)).toBe(true);
  });

  it('scales its offsets with the scene width', () => {
    expect(frame(0.5, 2, false).wgrpZ).toBeCloseTo(frame(0.5, 1, false).wgrpZ * 2, 6);
  });

  it('pinned progress goes 0 to 1 across the sticky range; unpinned across a screen', () => {
    expect(pinnedProgress(64, 3000, 64, 800)).toBe(0);
    expect(pinnedProgress(800 - 3000, 3000, 64, 800)).toBe(1);
    expect(pinnedProgress(500, 3000, 64, 800)).toBe(0);
    expect(unpinnedProgress(1000, 800)).toBe(0);
    expect(unpinnedProgress(0, 800)).toBe(1);
  });
});
