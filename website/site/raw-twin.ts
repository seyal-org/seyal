// Markdown twin of a docs page at /raw/<path>.md. Same format the Starlight site emitted: "# title", a blank
// line, then the body with root-relative Markdown links rebased onto the base path. The links keep their
// old (Starlight) paths on purpose so the twin stays byte-identical; those paths redirect to /docs/.
import type { DocsPage } from './docs-content.ts';
import { DOCS_HOME } from './docs-nav.ts';

export function rawTwin(page: Pick<DocsPage, 'title' | 'body'>, basePath: string): string {
  return `# ${page.title}\n\n${page.body.replace(/\]\(\/(?!\/)/g, `](${basePath.replace(/\/+$/, '')}/`)}`;
}

/** File path of the twin below out/. */
export const rawFile = (slug: string): string => `raw/${slug === DOCS_HOME ? 'index' : slug}.md`;
