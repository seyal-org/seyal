// @vitest-environment node
import { mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { CRAWLERS } from '@site/crawlers.ts';
import { blogPosts } from '@site/blog-content.ts';
import { LLMS_FULL_MAX_BYTES, SECURITY_EXPIRES_DAYS, contactFromSecurityMd, llmsFullTxt, llmsSections, llmsTxt, robotsTxt, securityTxt, sitemapXml } from '@site/discovery.ts';
import { emitDiscovery, sitemapEntries } from '@site/discovery-emit.ts';
import { docsPages } from '@site/docs-content.ts';
import { RAW_PAGES, rawPage, statusLine, type RawPageContext } from '@site/raw-pages.ts';
import { parseReleases, type Release } from '@site/releases-schema.ts';
import { DISCLOSURE } from '@site/security-points.ts';
import { repoRoot } from '@site/repo.ts';
import { join as j } from 'node:path';

const u = { siteUrl: 'https://example.org', basePath: '' };
const ub = { siteUrl: 'https://example.org', basePath: '/seyal' };
const rel = (tag: string, state: Release['state']): Release => ({ tag, date: '2027-01-05', commit: 'abc123456', state });
const data = (rs: Release[]) => parseReleases({ schema: 1, buildCommit: 'abc123456', releases: rs });
const ctx = (rs: Release[], urls = u): RawPageContext => ({ urls, releases: data(rs), analytics: { provider: 'none' } });

describe('robots.txt', () => {
  const txt = robotsTxt(u);
  it('allows every crawler the plan names, training included, and lists the sitemap', () => {
    for (const name of ['Googlebot', 'GPTBot', 'ClaudeBot', 'PerplexityBot', 'Google-Extended', 'CCBot', 'OAI-SearchBot', 'Claude-User']) {
      expect(txt).toMatch(new RegExp(`User-agent: ${name}\\nAllow: /\\n`));
    }
    expect(txt).toContain('Sitemap: https://example.org/sitemap.xml');
    expect(txt).not.toContain('/_next/'); // crawlers must be able to fetch CSS and JavaScript
    expect(txt).toContain('Disallow: /404');
  });
  it('one field closes one crawler', () => {
    const closed = robotsTxt(u, CRAWLERS.map((c) => (c.agent === 'GPTBot' ? { ...c, allow: false } : c)));
    expect(closed).toMatch(/User-agent: GPTBot\nDisallow: \/\n/);
    expect(closed).toMatch(/User-agent: ClaudeBot\nAllow: \//);
  });
  it('prefixes the base path', () => {
    expect(robotsTxt(ub)).toContain('Disallow: /seyal/404');
    expect(robotsTxt(ub)).toContain('Sitemap: https://example.org/seyal/sitemap.xml');
  });
});

describe('sitemap', () => {
  it('lists indexable pages once, never the 404 page or a redirect stub', () => {
    const routes = sitemapEntries().map((e) => e.route);
    expect(new Set(routes).size).toBe(routes.length);
    expect(routes).toContain('/');
    expect(routes).toContain('/docs/');
    expect(routes.some((r) => /404|_not-found/.test(r))).toBe(false);
    expect(routes).not.toContain('/start/overview/'); // legacy stub
    expect(routes.length).toBeGreaterThanOrEqual(docsPages().length + blogPosts().length + 8);
  }, 30_000); // reads the git date of every page: slow on a loaded machine
  it('is XML with escaped, absolute, sorted locations', () => {
    const xml = sitemapXml(u, [{ route: '/b/', lastmod: '2026-12-01' }, { route: '/a&b/' }]);
    expect(xml).toContain('<loc>https://example.org/a&amp;b/</loc>');
    expect(xml.indexOf('/a&amp;b/')).toBeLessThan(xml.indexOf('/b/'));
    expect(xml).toContain('<lastmod>2026-12-01</lastmod>');
  });
});

describe('llms.txt and llms-full.txt', () => {
  const docs = docsPages();
  const txt = llmsTxt({ urls: u, docs, posts: blogPosts(), status: statusLine(data([])) });
  it('follows the llmstxt.org shape: H1, blockquote, H2 link lists, Optional last', () => {
    const lines = txt.split('\n');
    expect(lines[0]).toBe('# Seyal');
    expect(lines[2]?.startsWith('> ')).toBe(true);
    const h2 = lines.filter((l) => l.startsWith('## '));
    expect(h2.at(-1)).toBe('## Optional');
    for (const l of lines.filter((x) => x.startsWith('- '))) expect(l).toMatch(/^- \[[^\]]+\]\(https:\/\/example\.org\/[^)]*\): .+$/);
  });
  it('lists every docs page once, agent guide first, and is honest about status', () => {
    for (const d of docs.filter((x) => x.slug !== '')) expect(txt.split(`(https://example.org/raw/${d.slug}.md)`).length - 1, d.slug).toBe(1);
    expect(txt.indexOf('(https://example.org/raw/agents/agent-guide.md)')).toBeLessThan(txt.indexOf('(https://example.org/raw/start/overview.md)'));
    expect(txt).toMatch(/Status: preview software for macOS on Apple Silicon\. There is no public release yet/);
    expect(txt).toContain('does not honour an Accept: text/markdown header');
    expect(llmsSections(docs)[0]?.slugs[0]).toBe('agents/agent-guide');
  });
  it('status follows the release data', () => {
    expect(statusLine(data([rel('v2027.01.05', 'beta')]))).toContain('Latest public beta: v2027.01.05');
    expect(statusLine(data([rel('v2027.02.01', 'stable'), rel('v2027.01.05', 'beta')]))).toContain('Latest public release: v2027.02.01');
    expect(statusLine(data([rel('v2026.12.16', 'withdrawn')]))).toContain('no public release yet');
  });
  it('llms-full.txt has every docs page with its source URL, in order, under the cap', () => {
    const full = llmsFullTxt(u, docs);
    expect(full.split('\n').filter((l) => l.startsWith('Source: https://example.org/docs/')).length).toBe(docs.length);
    expect(Buffer.byteLength(full)).toBeLessThan(LLMS_FULL_MAX_BYTES);
    expect(full).toBe(llmsFullTxt(u, docs)); // deterministic
  });
});

describe('security.txt', () => {
  const now = new Date('2026-12-22T10:00:00Z');
  it('takes its contact from SECURITY.md and expires within a year', () => {
    const contact = contactFromSecurityMd(readFileSync(j(repoRoot(), 'SECURITY.md'), 'utf8'));
    expect(contact).toBe(DISCLOSURE.reportUrl);
    const txt = securityTxt({ urls: ub, contact, policy: 'https://github.com/seyal-org/seyal/blob/main/SECURITY.md', now });
    expect(txt).toContain(`Contact: ${contact}`);
    expect(txt).toContain('Canonical: https://example.org/.well-known/security.txt');
    const exp = Date.parse(/Expires: (.+)/.exec(txt)?.[1] ?? '');
    expect(exp - now.getTime()).toBeLessThanOrEqual(365 * 864e5);
    expect(exp - now.getTime()).toBeGreaterThan(0);
    expect(SECURITY_EXPIRES_DAYS).toBeLessThan(365);
    expect(txt).not.toMatch(/@/);
  });
  it('fails without a reporting URL', () => {
    expect(() => contactFromSecurityMd('Email someone.')).toThrow(/no private vulnerability reporting URL/);
  });
});

describe('Markdown twins of the pages', () => {
  const none = ctx([rel('v2026.12.16', 'withdrawn')]);
  it('exist for the seven pages, start with their title and contain no HTML', () => {
    for (const p of RAW_PAGES) {
      const txt = rawPage(p.name, none);
      expect(txt.startsWith(`# ${p.title}\n`)).toBe(true);
      expect(txt.replace(/```[\s\S]*?```/g, '').replace(/`[^`]*`/g, '')).not.toMatch(/<\/?[a-z][^>]*>/i);
    }
  });
  it('shows no install line while no public release exists, and one per public channel after', () => {
    expect(rawPage('download', none)).not.toMatch(/brew|\.zip|shasum/i);
    expect(rawPage('download', none)).toContain('No public release yet');
    const beta = rawPage('download', ctx([rel('v2027.01.05', 'beta')]));
    expect(beta).toContain('brew install --cask seyal-org/tap/seyal@beta');
    expect(beta).toContain('v2027.01.05');
  });
  it('faq answers are the page answers', () => {
    expect(rawPage('faq', none)).toContain('Not yet. The December 16 download was withdrawn.');
    expect(rawPage('faq', ctx([rel('v2027.01.05', 'beta')]))).toContain('Yes. The Download page lists the current release');
  });
  it('privacy follows the analytics setting', () => {
    expect(rawPage('privacy', none)).toContain('This website does not count visits.');
    const counting = { ...none, analytics: { provider: 'console', vitalsSample: 0.25 } as const };
    expect(rawPage('privacy', counting)).toContain('test build');
  });
});

describe('emitDiscovery', () => {
  it('writes the files, deterministically for a fixed build time', () => {
    const now = new Date('2026-12-22T10:00:00Z');
    const a = mkdtempSync(join(tmpdir(), 'seo-a-'));
    const b = mkdtempSync(join(tmpdir(), 'seo-b-'));
    const ra = emitDiscovery(a, u, { provider: 'none' }, now);
    emitDiscovery(b, u, { provider: 'none' }, now);
    for (const f of ra.files) expect(readFileSync(join(a, f), 'utf8')).toBe(readFileSync(join(b, f), 'utf8'));
    expect(ra.files).toEqual(expect.arrayContaining(['robots.txt', 'sitemap.xml', 'llms.txt', 'llms-full.txt', '.well-known/security.txt', 'raw/home.md', 'raw/privacy.md']));
    // Two full emits (every docs page rendered to its twin and concatenated into llms-full.txt): about 2 s alone, more than the
    // 5 s default on a loaded machine. The work is fixed, so the timeout is the honest fix, not a retry.
  }, 30_000);
});
