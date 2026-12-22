// Docs loader: reads website/src/content/docs/**/*.md (the only copy), validates every file's frontmatter
// with the strict schema and returns pages keyed by sidebar slug. Node only.
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join, relative, sep } from 'node:path';
import { z } from 'zod';
import { DOCS_HOME } from './docs-nav.ts';
import { docsFrontmatter } from './docs-schema.ts';
import { splitFrontmatter } from './frontmatter.ts';
import { docsDir, repoRelative } from './repo.ts';

export type DocsPage = {
  /** Sidebar slug: 'start/install', 'agents', or '' for the docs home. */
  readonly slug: string;
  readonly title: string;
  readonly description: string;
  /** Markdown after the frontmatter, trimmed (the body the Starlight twin used). */
  readonly body: string;
  /** Repository path of the source file. */
  readonly source: string;
  readonly file: string;
};

const walk = (dir: string): string[] =>
  readdirSync(dir).flatMap((n) => {
    const p = join(dir, n);
    return statSync(p).isDirectory() ? walk(p) : [p];
  });

/** Slug of a file path below the docs directory. */
export function slugOf(file: string, root: string): string {
  const rel = relative(root, file).split(sep).join('/').replace(/\.md$/, '');
  return rel === 'index' ? DOCS_HOME : rel;
}

export function loadDocs(root: string = docsDir()): DocsPage[] {
  const files = walk(root).filter((f) => f.endsWith('.md')).sort();
  return files.map((file) => {
    const name = relative(root, file);
    const { data, body } = splitFrontmatter(readFileSync(file, 'utf8'), name);
    const parsed = docsFrontmatter.safeParse(data);
    if (!parsed.success) throw new Error(`${name}: invalid frontmatter\n${z.prettifyError(parsed.error)}`);
    return { slug: slugOf(file, root), ...parsed.data, body: body.trim(), source: repoRelative(file), file };
  });
}

let cache: DocsPage[] | undefined;
export const docsPages = (): DocsPage[] => (cache ??= loadDocs());
/** Human title of a docs file given as `terminal/git-review.md` (below the docs tree) or as its repository path; the path itself if unknown. */
export function docTitle(path: string): string {
  const hit = docsPages().find((p) => p.source === path || p.source.replace(/^.*website\/src\/content\/docs\//, '') === path);
  return hit?.title ?? path;
}
export const docsPage = (slug: string): DocsPage => {
  const page = docsPages().find((p) => p.slug === slug);
  if (!page) throw new Error(`no docs page ${JSON.stringify(slug)}`);
  return page;
};
