// A small synthetic out/ tree that satisfies scripts/seo-checks.mjs for a given origin and base path, built from the real
// registries (route list, discovery files, twins, JSON-LD builders) with hand-written minimal pages. Tests break one thing
// at a time to prove each rule fails, without a Next build and without reading the caller's environment.
import { copyFileSync, mkdirSync, mkdtempSync, readdirSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { FAQ, answerFor } from '@site/faq.ts';
import { emitDiscovery, sitemapEntries } from '@site/discovery-emit.ts';
import { docsPages } from '@site/docs-content.ts';
import { rawPath } from '@site/docs-nav.ts';
import { faqPage, graphOf, serializeJsonLd } from '@site/jsonld.ts';
import { OG_IMAGES } from '@site/og.ts';
import { rawTwin } from '@site/raw-twin.ts';

const esc = (s: string) => s.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;');
const put = (path: string, text: string) => {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, text);
};

export type FixtureEnv = { siteUrl: string; basePath: string };

export function makeSite(env: FixtureEnv, now = new Date()): string {
  const dir = mkdtempSync(join(tmpdir(), 'seo-site-'));
  const root = `${env.siteUrl}${env.basePath}`;
  const pub = join(process.cwd(), 'public');
  for (const f of readdirSync(pub).filter((n) => /\.(png|svg)$/.test(n))) {
    mkdirSync(dir, { recursive: true });
    copyFileSync(join(pub, f), join(dir, f));
  }
  mkdirSync(join(dir, 'og'));
  for (const o of Object.values(OG_IMAGES)) copyFileSync(join(pub, o.path), join(dir, o.path.slice(1)));
  put(
    join(dir, 'manifest.webmanifest'),
    JSON.stringify({
      name: 'Seyal',
      short_name: 'Seyal',
      start_url: `${env.basePath}/`,
      theme_color: '#17181b',
      background_color: '#17181b',
      icons: [{ src: `${env.basePath}/icon-192.png`, sizes: '192x192', type: 'image/png' }],
    }),
  );
  const docs = new Map(docsPages().map((d) => [d.slug, d]));
  const entries = sitemapEntries();
  entries.forEach((e, n) => {
    const route = e.route;
    const img = `${root}${route.startsWith('/docs/') ? OG_IMAGES.docs.path : OG_IMAGES.default.path}`;
    const alt = OG_IMAGES.default.alt;
    const title = `Page ${n} | Seyal`;
    const description = `Description of page ${n}, long enough to sit inside the allowed range of characters.`;
    const url = `${root}${route}`;
    const slug = route.startsWith('/docs/') ? route.slice('/docs/'.length).replace(/\/$/, '') : undefined;
    const twin = slug !== undefined && docs.has(slug) ? `<link rel="alternate" type="text/markdown" href="${root}${rawPath(slug)}"/>` : '';
    const isFaq = route === '/faq/';
    const ld = graphOf(env, isFaq ? [faqPage(env, FAQ.map((f) => ({ question: f.question, answer: answerFor(f, 'no-public-release') })))] : []);
    const body = isFaq ? FAQ.map((f) => `<h2>${esc(f.question)}</h2><p>${esc(answerFor(f, 'no-public-release').replace(/`/g, ''))}</p>`).join('') : '';
    const meta = (k: string, v: string) => `<meta property="${k}" content="${esc(v)}"/>`;
    const html = `<!DOCTYPE html><html lang="en"><head><meta charSet="utf-8"/><title>${esc(title)}</title><meta name="description" content="${esc(description)}"/><meta name="theme-color" content="#17181b"/><link rel="manifest" href="${env.basePath}/manifest.webmanifest"/><meta name="robots" content="index, follow"/><link rel="canonical" href="${url}"/><link rel="alternate" type="application/atom+xml" href="${root}/blog/feed.xml"/>${twin}${meta('og:title', title)}${meta('og:description', description)}${meta('og:url', url)}${meta('og:site_name', 'Seyal')}${meta('og:image', img)}${meta('og:image:width', '1200')}${meta('og:image:height', '630')}${meta('og:image:alt', alt)}<meta name="twitter:card" content="summary_large_image"/><meta name="twitter:title" content="${esc(title)}"/><meta name="twitter:image" content="${img}"/><meta name="twitter:image:alt" content="${esc(alt)}"/><link rel="icon" href="${env.basePath}/icon.svg" type="image/svg+xml"/><script type="application/ld+json">${serializeJsonLd(ld)}</script></head><body><h1>Page ${n}</h1>${body}</body></html>`;
    put(join(dir, route.slice(1), 'index.html'), html);
  });
  for (const d of docs.values()) put(join(dir, rawPath(d.slug).slice(1)), rawTwin(d, env.basePath));
  put(join(dir, '404.html'), '<html lang="en"><head><meta name="robots" content="noindex"/></head><body><h1>Not found</h1></body></html>');
  put(
    join(dir, 'start/overview/index.html'),
    `<html><head><meta name="robots" content="noindex"/><link rel="canonical" href="${root}/docs/start/overview/"/><meta http-equiv="refresh" content="0;url=${env.basePath}/docs/start/overview/"/></head></html>`,
  );
  put(join(dir, 'blog/feed.xml'), '<feed/>');
  emitDiscovery(dir, env, { provider: 'none' }, now);
  return dir;
}
