import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

// The analytics-on build has its own recorded lazy-chunk baseline (OUT_DIR=out-plausible selects the key
// `turbopack-plausible` in scripts/check-js-size.mjs); the caps still apply to it.
const baseline = JSON.parse(readFileSync(join(process.cwd(), 'size-baseline.json'), 'utf8')) as {
  limits: { lazyChunkCapGz: number };
  measured: Record<string, { lazyChunksGz?: number[] }>;
};

describe('size baseline', () => {
  const def = baseline.measured.turbopack?.lazyChunksGz ?? [];
  const plausible = baseline.measured['turbopack-plausible']?.lazyChunksGz ?? [];
  it('records the default build and the analytics build separately', () => {
    expect(def.length).toBeGreaterThan(0);
    expect(plausible.length).toBeGreaterThan(0);
  });
  it('the analytics build has the default build chunks plus the analytics trigger chunk', () => {
    expect(plausible.length).toBe(def.length + 1);
  });
  it('every recorded lazy chunk is within the cap', () => {
    for (const n of [...def, ...plausible]) expect(n).toBeLessThanOrEqual(baseline.limits.lazyChunkCapGz);
  });
});
