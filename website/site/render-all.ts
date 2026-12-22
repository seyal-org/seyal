// Renders every docs page and blog post into .content/ (see site/rendered.ts). Node only.
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname } from 'node:path';
import { blogPosts } from './blog-content.ts';
import { docsPages } from './docs-content.ts';
import { renderMarkdown } from './markdown.ts';
import { CONTENT_DIR, entryFile, sourceHash, type RenderedEntry } from './rendered.ts';
import { publicDir } from './repo.ts';

export async function renderAll(basePath: string): Promise<{ docs: number; blog: number }> {
  rmSync(CONTENT_DIR(), { recursive: true, force: true });
  const docsSlugs = new Set(docsPages().map((p) => p.slug));
  const write = (kind: 'docs' | 'blog', slug: string, entry: RenderedEntry) => {
    const file = entryFile(kind, slug);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, JSON.stringify(entry));
  };
  for (const p of docsPages()) {
    const r = await renderMarkdown(p.body, { basePath, docsSlugs, strictLinks: true, publicDir: publicDir() });
    write('docs', p.slug, { source: sourceHash(p.body), basePath, html: r.html, headings: r.headings });
  }
  for (const p of blogPosts()) {
    const r = await renderMarkdown(p.body, { basePath, docsSlugs, strictLinks: false, publicDir: publicDir() });
    write('blog', p.slug, { source: sourceHash(p.body), basePath, html: r.html, headings: r.headings });
  }
  return { docs: docsPages().length, blog: blogPosts().length };
}
