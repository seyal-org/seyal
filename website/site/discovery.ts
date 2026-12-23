// Files for crawlers and agents, built from typed registries: robots.txt, sitemap.xml, llms.txt, llms-full.txt and
// .well-known/security.txt. Pure string builders (the emitter in site/discovery-emit.ts gathers the data and writes
// them), deterministic for the same inputs. llms.txt follows the llmstxt.org proposal (a proposal, not a standard);
// llms-full.txt is a community convention that the proposal does not define.
import { BLOG_ENABLED } from './flags.ts';
import { CRAWLERS, DISALLOWED_PATHS, type Crawler } from './crawlers.ts';
import { DOCS_SIDEBAR, docsPath, rawPath } from './docs-nav.ts';
import type { DocsPage } from './docs-content.ts';
import { RAW_PAGES, rawPagePath } from './raw-pages.ts';
import { rawTwin } from './raw-twin.ts';
import { absoluteUrl, type SiteUrls } from './seo.ts';
import { PRODUCT_DESCRIPTION } from './product.ts';

const xml = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

export const SITEMAP_PATH = '/sitemap.xml';
export const LLMS_PATH = '/llms.txt';
export const LLMS_FULL_PATH = '/llms-full.txt';
export const SECURITY_TXT_PATH = '/.well-known/security.txt';
/** llms-full.txt is checked against this size (bytes) at build time. */
export const LLMS_FULL_MAX_BYTES = 1_000_000;
/** security.txt `Expires` is this many days after the build (RFC 9116 asks for less than a year). */
export const SECURITY_EXPIRES_DAYS = 300;

export function robotsTxt(u: SiteUrls, crawlers: readonly Crawler[] = CRAWLERS): string {
  const rules = (allow: boolean): string[] => (allow ? ['Allow: /', ...DISALLOWED_PATHS.map((p) => `Disallow: ${u.basePath}${p}`)] : ['Disallow: /']);
  const out = ['# Generated from site/crawlers.ts. Search, retrieval and training crawlers are all allowed (PRODUCTION-PLAN section 4).', ''];
  for (const purpose of ['search', 'retrieval', 'training'] as const) {
    for (const c of crawlers.filter((x) => x.purpose === purpose)) out.push(`# ${purpose}`, `User-agent: ${c.agent}`, ...rules(c.allow), '');
  }
  out.push('User-agent: *', ...rules(true), '', `Sitemap: ${absoluteUrl(u, SITEMAP_PATH)}`, '');
  return out.join('\n');
}

export type SitemapEntry = { readonly route: string; /** YYYY-MM-DD, only when the source's date is known. */ readonly lastmod?: string | undefined };

export function sitemapXml(u: SiteUrls, entries: readonly SitemapEntry[]): string {
  const sorted = [...entries].sort((a, b) => a.route.localeCompare(b.route));
  return [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">',
    ...sorted.map((e) => `  <url><loc>${xml(absoluteUrl(u, e.route))}</loc>${e.lastmod ? `<lastmod>${e.lastmod}</lastmod>` : ''}</url>`),
    '</urlset>',
    '',
  ].join('\n');
}

export type LlmsInput = {
  readonly urls: SiteUrls;
  readonly docs: readonly DocsPage[];
  readonly posts: readonly { readonly slug: string; readonly title: string; readonly description: string }[];
  /** One line stating the release state (site/raw-pages.ts `statusLine`). */
  readonly status: string;
};

const oneLine = (s: string) => s.replace(/\s+/g, ' ').trim();
const item = (title: string, url: string, note: string) => `- [${oneLine(title).replace(/[[\]]/g, '')}](${url}): ${oneLine(note)}`;
const AGENT_GUIDE = 'agents/agent-guide';

/** Docs sections of llms.txt: the sidebar groups, with the agent guide leading the first one. */
export function llmsSections(docs: readonly DocsPage[]): { readonly heading: string; readonly slugs: readonly string[] }[] {
  const have = new Set(docs.map((d) => d.slug));
  const groups = DOCS_SIDEBAR.map((g) => ({ heading: g.display ?? g.label, slugs: g.items.filter((s) => s !== AGENT_GUIDE && have.has(s)) }));
  const first = groups[0];
  if (first && have.has(AGENT_GUIDE)) groups[0] = { ...first, slugs: [AGENT_GUIDE, ...first.slugs] };
  return groups;
}

export function llmsTxt(i: LlmsInput): string {
  const u = i.urls;
  const bySlug = new Map(i.docs.map((d) => [d.slug, d]));
  const out = [
    '# Seyal',
    '',
    `> ${PRODUCT_DESCRIPTION}`,
    '',
    i.status,
    '',
    `Every docs page has a Markdown twin at ${absoluteUrl(u, '/raw/<path>.md')}; the same pages in one file are at ${absoluteUrl(u, LLMS_FULL_PATH)}. This site is static: it does not honour an Accept: text/markdown header, so use these URLs.`,
    '',
  ];
  for (const g of llmsSections(i.docs)) {
    out.push(`## ${g.heading}`, '');
    for (const slug of g.slugs) {
      const d = bySlug.get(slug);
      if (d) out.push(item(d.title, absoluteUrl(u, rawPath(slug)), d.description));
    }
    out.push('');
  }
  out.push('## Project', '');
  out.push(item('Seyal at a glance', absoluteUrl(u, rawPagePath('home')), 'What it is, its status and where to read more.'));
  for (const p of RAW_PAGES.filter((x) => x.name !== 'home')) out.push(item(p.title, absoluteUrl(u, rawPagePath(p.name)), `The ${p.title} page as Markdown.`));
  out.push('');
  out.push('## Optional', '');
  out.push(item('Changelog', absoluteUrl(u, '/changelog/'), 'Release tags and their states.'));
  if (BLOG_ENABLED) {
    out.push(item('Blog', absoluteUrl(u, '/blog/'), 'Engineering posts written from the repository documents and tests.'));
    for (const p of i.posts) out.push(item(p.title, absoluteUrl(u, `/blog/${p.slug}/`), p.description));
    out.push(item('Blog feed', absoluteUrl(u, '/blog/feed.xml'), 'Atom feed of the blog.'));
  }
  out.push('');
  return out.join('\n');
}

/** Every docs raw twin, in llms.txt order, each preceded by its canonical URL. */
export function llmsFullTxt(u: SiteUrls, docs: readonly DocsPage[]): string {
  const bySlug = new Map(docs.map((d) => [d.slug, d]));
  const order = [
    ...llmsSections(docs).flatMap((g) => g.slugs),
  ];
  const home = bySlug.get('');
  const ordered = [...(home ? [''] : []), ...order];
  const parts = [
    '# Seyal documentation (all pages)',
    '',
    `> Every docs page of ${absoluteUrl(u, '/docs/')} in one file, in reading order. Each page is preceded by its canonical URL. Index: ${absoluteUrl(u, LLMS_PATH)}.`,
    '',
  ];
  for (const slug of ordered) {
    const d = bySlug.get(slug);
    if (!d) continue;
    parts.push('---', '', `Source: ${absoluteUrl(u, docsPath(slug))}`, '', rawTwin(d, u.basePath), '');
  }
  return parts.join('\n');
}

export type SecurityTxtInput = {
  readonly urls: SiteUrls;
  readonly contact: string;
  readonly policy: string;
  /** Build time. */
  readonly now: Date;
};

/** RFC 9116. Canonical is always the host-root location, the only place the file is valid. */
export function securityTxt(i: SecurityTxtInput): string {
  const expires = new Date(Date.UTC(i.now.getUTCFullYear(), i.now.getUTCMonth(), i.now.getUTCDate() + SECURITY_EXPIRES_DAYS)).toISOString().replace(/\.\d+Z$/, 'Z');
  return [
    '# Generated at build time from SECURITY.md. Valid only when served from the host root (/.well-known/security.txt).',
    `Contact: ${i.contact}`,
    `Expires: ${expires}`,
    'Preferred-Languages: en',
    `Canonical: ${i.urls.siteUrl}${SECURITY_TXT_PATH}`,
    `Policy: ${i.policy}`,
    '',
  ].join('\n');
}

/** First private-reporting URL in SECURITY.md, or an error: the contact must come from the policy file. */
export function contactFromSecurityMd(text: string): string {
  const m = /https:\/\/github\.com\/[A-Za-z0-9._-]+\/[A-Za-z0-9._-]+\/security\/advisories\/new/.exec(text);
  if (!m) throw new Error('SECURITY.md has no private vulnerability reporting URL for security.txt Contact');
  return m[0];
}
