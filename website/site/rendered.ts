// Pre-rendered Markdown. `scripts/render-content.mjs` (npm prebuild/predev) renders every docs page and blog post
// to .content/<kind>/<slug>.json with site/markdown.ts. Pages only read these files, so the unified and Shiki
// toolchain stays out of the Next.js bundle graph: bundling it adds async-module support to the browser
// runtime that every route downloads (measured +0.45 KB gz shared). The file records a hash of its source, so
// a page refuses stale output instead of showing it.
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import type { Heading } from './markdown.ts';
import { APP_ROOT } from './repo.ts';

export type RenderedEntry = {
  readonly source: string;
  readonly basePath: string;
  readonly html: string;
  readonly headings: readonly Heading[];
};

/** SEYAL_CONTENT_DIR lets tests render into a temporary directory. */
export const CONTENT_DIR = (): string => process.env.SEYAL_CONTENT_DIR ?? join(APP_ROOT, '.content');
export const entryFile = (kind: 'docs' | 'blog', slug: string): string => join(CONTENT_DIR(), kind, `${slug === '' ? 'index' : slug.replace(/\//g, '__')}.json`);
export const sourceHash = (markdown: string): string => createHash('sha256').update(markdown).digest('hex');

export function readRendered(kind: 'docs' | 'blog', slug: string, markdown: string, basePath: string): RenderedEntry {
  let entry: RenderedEntry;
  try {
    entry = JSON.parse(readFileSync(entryFile(kind, slug), 'utf8')) as RenderedEntry;
  } catch {
    throw new Error(`no rendered content for ${kind}/${slug || 'index'}: run \`npm run render\` (npm run build and dev do it first)`);
  }
  if (entry.source !== sourceHash(markdown) || entry.basePath !== basePath) {
    throw new Error(`rendered content for ${kind}/${slug || 'index'} is stale (source or BASE_PATH changed): run \`npm run render\``);
  }
  return entry;
}
