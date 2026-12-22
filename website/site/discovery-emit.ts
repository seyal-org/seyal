// Gathers the registries and writes the discovery files and the page twins into out/. Called by scripts/postbuild.mjs.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import type { AnalyticsConfig } from './analytics/config.ts';
import { blogPosts } from './blog-content.ts';
import { contactFromSecurityMd, LLMS_FULL_MAX_BYTES, LLMS_FULL_PATH, LLMS_PATH, llmsFullTxt, llmsTxt, robotsTxt, securityTxt, sitemapXml, SITEMAP_PATH, SECURITY_TXT_PATH, type SitemapEntry } from './discovery.ts';
import { docsPages } from './docs-content.ts';
import { docsPath, rawPath } from './docs-nav.ts';
import { PAGES, REPO_URL } from './nav.ts';
import { RAW_PAGES, rawPage, rawPagePath, statusLine, type RawPageContext } from './raw-pages.ts';
import { parseReleases } from './releases-schema.ts';
import { lastCommitDate, repoRoot } from './repo.ts';
import type { SiteUrls } from './seo.ts';

/** Routes in the sitemap: every indexable page. The 404 page and redirect stubs are never in it. */
export function sitemapEntries(): SitemapEntry[] {
  const docs = docsPages();
  const posts = blogPosts();
  const docRoutes = new Set(docs.map((d) => docsPath(d.slug)));
  const newest = posts.map((p) => p.updated ?? p.date).sort().at(-1);
  const pages = PAGES.filter((p) => !docRoutes.has(p.href)).map((p) => ({ route: p.href, lastmod: p.href === '/blog/' ? newest : undefined }));
  return [
    ...pages,
    ...docs.map((d) => ({ route: docsPath(d.slug), lastmod: lastCommitDate(d.file)?.slice(0, 10) })),
    ...posts.map((p) => ({ route: `/blog/${p.slug}/`, lastmod: p.updated ?? p.date })),
  ];
}

// Read as a file: Node cannot import JSON from TypeScript without an import attribute (site/releases.ts is for the bundler).
const RELEASES = parseReleases(JSON.parse(readFileSync(fileURLToPath(new URL('./generated/releases.json', import.meta.url)), 'utf8')));

function write(path: string, text: string): void {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, text);
}

export type DiscoveryResult = { readonly files: readonly string[]; readonly llmsFullBytes: number; readonly rawPages: number };

export function emitDiscovery(outDir: string, urls: SiteUrls, analytics: AnalyticsConfig, now: Date): DiscoveryResult {
  const files: string[] = [];
  const put = (path: string, text: string) => {
    write(join(outDir, path), text);
    files.push(path);
  };
  const docs = docsPages();
  const ctx: RawPageContext = { urls, releases: RELEASES, analytics };
  for (const p of RAW_PAGES) put(rawPagePath(p.name).slice(1), rawPage(p.name, ctx));
  const full = llmsFullTxt(urls, docs);
  const bytes = Buffer.byteLength(full);
  if (bytes > LLMS_FULL_MAX_BYTES) throw new Error(`llms-full.txt is ${bytes} bytes, over the ${LLMS_FULL_MAX_BYTES} byte cap (site/discovery.ts)`);
  put(LLMS_FULL_PATH.slice(1), full);
  put(LLMS_PATH.slice(1), llmsTxt({ urls, docs, posts: blogPosts(), status: statusLine(RELEASES) }));
  put('robots.txt', robotsTxt(urls));
  put(SITEMAP_PATH.slice(1), sitemapXml(urls, sitemapEntries()));
  const policy = join(repoRoot(), 'SECURITY.md');
  if (!existsSync(policy)) throw new Error('SECURITY.md not found: security.txt takes its Contact from it');
  put(SECURITY_TXT_PATH.slice(1), securityTxt({ urls, contact: contactFromSecurityMd(readFileSync(policy, 'utf8')), policy: `${REPO_URL}/blob/main/SECURITY.md`, now }));
  // GitHub Pages ignores dot directories (.well-known) unless the site opts out of Jekyll processing.
  put('.nojekyll', '');
  return { files, llmsFullBytes: bytes, rawPages: RAW_PAGES.length };
}

/** Docs twin paths with their canonical pages: header-capable hosts send these as `Link: rel=canonical`. */
export const rawCanonicals = (urls: SiteUrls): { readonly path: string; readonly canonical: string }[] =>
  docsPages().map((d) => ({ path: rawPath(d.slug), canonical: `${urls.siteUrl}${urls.basePath}${docsPath(d.slug)}` }));
