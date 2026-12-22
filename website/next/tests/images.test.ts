import { execFileSync } from 'node:child_process';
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

  it('every recorded commit exists and is the last one that touched its source (skipped without full history)', (ctx) => {
    const git = (...args: string[]) =>
      execFileSync('git', args, { cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
    try {
      // A shallow clone (CI's default checkout) cannot know older commits: skip there instead of failing.
      if (git('rev-parse', '--is-shallow-repository') === 'true') return ctx.skip();
    } catch {
      return ctx.skip(); // no git, or not a checkout
    }
    for (const img of manifest.images) {
      expect(() => git('cat-file', '-e', `${img.commit}^{commit}`), `${img.commit} exists`).not.toThrow();
      const last = git('log', '-1', '--format=%H', '--', join('..', '..', img.source));
      expect(last.startsWith(img.commit), `${img.source}: last change is ${last}`).toBe(true);
    }
  });

  it('appImage gives three widths per format and the caption wording of section 6f with the commit', () => {
    const i = appImage('activity-sidebar');
    expect(i.srcset.avif.split(', ')).toHaveLength(3);
    expect(i.width).toBe(1920);
    expect(i.height).toBe(1080);
    expect(captionFor(i)).toBe(
      `Synthetic sample from a development build, rendered offscreen by the scene runner. Added to the repository in ${i.commit}.`,
    );
    expect(captionFor(i)).not.toMatch(/retouch/i);
    expect(i.commit).toMatch(/^[0-9a-f]{9}$/);
  });
});
