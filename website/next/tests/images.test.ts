import { createHash } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import manifest from '@site/images.json';
import { appImage, captionFor } from '@site/images.ts';

const root = process.cwd();
const sha = (p: string) => createHash('sha256').update(readFileSync(p)).digest('hex');

describe('app images', () => {
  it('every output exists with the recorded hash, 3 widths x 3 formats, one aspect ratio', () => {
    expect(manifest.images.length).toBeGreaterThanOrEqual(2);
    for (const img of manifest.images) {
      expect(img.variants).toHaveLength(9);
      for (const v of img.variants) {
        const p = join(root, 'public', 'images', 'app', v.file);
        expect(existsSync(p), v.file).toBe(true);
        expect(sha(p)).toBe(v.sha256);
        expect(Math.abs(v.height / v.width - img.sourceHeight / img.sourceWidth)).toBeLessThan(0.002);
      }
    }
  });

  it('every source capture is the committed file with the recorded hash', () => {
    for (const img of manifest.images) {
      const p = join(root, '..', '..', img.source);
      expect(sha(p), img.source).toBe(img.sourceSha256);
    }
  });

  it('ASSETS.md records each source, its sha256 and the conversion command', () => {
    const assets = readFileSync(join(root, 'ASSETS.md'), 'utf8');
    expect(assets).toContain('node scripts/make-images.mjs');
    for (const img of manifest.images) {
      expect(assets).toContain(img.source);
      expect(assets).toContain(img.sourceSha256.slice(0, 16));
    }
  });

  it('appImage gives three widths per format and the synthetic-sample caption with the commit', () => {
    const i = appImage('activity-sidebar');
    expect(i.srcset.avif.split(', ')).toHaveLength(3);
    expect(i.width).toBe(1920);
    expect(i.height).toBe(1080);
    expect(captionFor(i)).toBe(`Synthetic sample, development build, commit ${i.commit}.`);
    expect(i.commit).toMatch(/^[0-9a-f]{9}$/);
  });
});
