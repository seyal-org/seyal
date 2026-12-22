// @vitest-environment node
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { OG_HEIGHT, OG_IMAGES, OG_WIDTH } from '@site/og.ts';
import { ogSvg } from '@site/og-svg.ts';
import recorded from '@site/og-sources.json';

const publicDir = join(process.cwd(), 'public');

describe('Open Graph images', () => {
  for (const img of Object.values(OG_IMAGES)) {
    it(`${img.id}: 1200x630 PNG rendered from the recorded SVG source`, () => {
      const png = readFileSync(join(publicDir, img.path));
      expect(png.subarray(1, 4).toString()).toBe('PNG');
      expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual([OG_WIDTH, OG_HEIGHT]);
      expect(createHash('sha256').update(ogSvg(img.id, publicDir)).digest('hex')).toBe((recorded as Record<string, string>)[img.id]);
      expect(img.alt.length).toBeGreaterThan(20);
      expect(img.alt.length).toBeLessThanOrEqual(160);
    });
  }
});
