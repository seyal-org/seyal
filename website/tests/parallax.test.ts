import { describe, expect, it } from 'vitest';
import { parallaxOffset, viewportProgress } from '@/components/scenes/real-app/parallax-math';

describe('parallax maths', () => {
  it('is zero when the slot is centred, positive below the centre of the screen, clamped', () => {
    expect(parallaxOffset(450, 900, 40)).toBe(0);
    expect(viewportProgress(900, 900)).toBeCloseTo(-0.5);
    expect(parallaxOffset(900, 900, 40)).toBe(-20);
    expect(parallaxOffset(0, 900, 40)).toBe(20);
    expect(viewportProgress(5000, 900)).toBe(-1);
    expect(viewportProgress(-5000, 900)).toBe(1);
    expect(parallaxOffset(10, 0, 40)).toBe(0);
  });

  it('a deeper layer moves further', () => {
    expect(Math.abs(parallaxOffset(100, 900, 44))).toBeGreaterThan(Math.abs(parallaxOffset(100, 900, 18)));
  });
});
