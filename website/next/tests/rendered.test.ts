import { existsSync, mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { renderAll } from '@site/render-all.ts';
import { docsPages } from '@site/docs-content.ts';
import { entryFile, readRendered } from '@site/rendered.ts';

describe('pre-rendered content', () => {
  it('renders every page, and a page refuses output that is stale or for another base path', async () => {
    // Never touch the real .content/ that a build may be using.
    process.env.SEYAL_CONTENT_DIR = mkdtempSync(join(tmpdir(), 'seyal-content-'));
    const n = await renderAll('');
    expect(n.docs).toBe(docsPages().length);
    const page = docsPages().find((p) => p.slug === 'start/install');
    expect(page && existsSync(entryFile('docs', page.slug))).toBe(true);
    expect(readRendered('docs', 'start/install', page?.body ?? '', '').html).toContain('<h2');
    expect(() => readRendered('docs', 'start/install', `${page?.body}\nchanged`, '')).toThrow(/stale/);
    expect(() => readRendered('docs', 'start/install', page?.body ?? '', '/seyal')).toThrow(/stale/);
    expect(() => readRendered('docs', 'nope', '', '')).toThrow(/npm run render/);
  }, 60000);
});
