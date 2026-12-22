import { BLOG_ENABLED } from '@site/flags.ts';
import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { blogPosts } from '@site/blog-content.ts';
import { docsPages } from '@site/docs-content.ts';
import { DESCRIPTION_MAX, DESCRIPTION_MIN, MARKETING_SEO, TITLE_MAX, fullTitle, pageMetadata, pageSeo } from '@site/seo.ts';
import { routeBuilt } from './routes';

const u = { siteUrl: 'https://example.org', basePath: '/seyal' };

describe('page metadata helper', () => {
  it('canonical, robots, Open Graph, Twitter and alternates for a docs page', () => {
    const m = pageMetadata({ route: '/docs/start/install/', title: 'Install Seyal', description: 'a'.repeat(60), ogImage: 'docs', raw: '/raw/start/install.md' }, u);
    expect(m.alternates?.canonical).toBe('https://example.org/seyal/docs/start/install/');
    expect(m.alternates?.types).toMatchObject({ 'text/markdown': 'https://example.org/seyal/raw/start/install.md', ...(BLOG_ENABLED ? { 'application/atom+xml': 'https://example.org/seyal/blog/feed.xml' } : {}) });
    expect(m.robots).toEqual({ index: true, follow: true });
    expect(m.openGraph).toMatchObject({ url: 'https://example.org/seyal/docs/start/install/', siteName: 'Seyal', type: 'website' });
    expect(JSON.stringify(m.openGraph?.images)).toContain('https://example.org/seyal/og/docs.png');
    expect(m.twitter).toMatchObject({ card: 'summary_large_image' });
  });
  it('blog posts are articles with dates', () => {
    const m = pageMetadata({ route: '/blog/x/', title: 'x', description: 'a'.repeat(60), ogImage: 'blog', ogType: 'article', published: '2026-12-01', modified: '2026-12-02', author: 'Seyal maintainers' }, { siteUrl: 'https://example.org', basePath: '' });
    expect(m.openGraph).toMatchObject({ type: 'article', publishedTime: '2026-12-01', modifiedTime: '2026-12-02' });
  });
  it('title suffix only while the title stays within the limit', () => {
    expect(fullTitle('FAQ')).toBe('FAQ | Seyal');
    const long = 'x'.repeat(TITLE_MAX - 5);
    expect(fullTitle(long)).toBe(long);
  });
});

describe('registered pages', () => {
  it('every marketing route is a built page, with title and description in range and unique', () => {
    const titles = new Set<string>();
    const descriptions = new Set<string>();
    for (const route of Object.keys(MARKETING_SEO)) {
      const seo = pageSeo(route);
      expect(routeBuilt(route) || route === '/').toBe(true);
      const title = pageMetadata(seo, u).title as { absolute: string };
      expect(title.absolute.length).toBeLessThanOrEqual(TITLE_MAX);
      expect(seo.description.length).toBeGreaterThanOrEqual(DESCRIPTION_MIN);
      expect(seo.description.length).toBeLessThanOrEqual(DESCRIPTION_MAX);
      expect(titles.has(title.absolute)).toBe(false);
      expect(descriptions.has(seo.description)).toBe(false);
      titles.add(title.absolute);
      descriptions.add(seo.description);
      if (seo.raw) expect(seo.raw).toMatch(/^\/raw\/[a-z]+\.md$/);
    }
  });
  it('docs and blog frontmatter fit the limits', () => {
    for (const d of docsPages()) {
      expect(d.description.length, d.slug).toBeGreaterThanOrEqual(DESCRIPTION_MIN);
      expect(d.description.length, d.slug).toBeLessThanOrEqual(DESCRIPTION_MAX);
      expect(fullTitle(d.title).length, d.slug).toBeLessThanOrEqual(TITLE_MAX);
    }
    for (const p of blogPosts()) {
      expect(p.description.length).toBeGreaterThanOrEqual(DESCRIPTION_MIN);
      expect(p.description.length).toBeLessThanOrEqual(DESCRIPTION_MAX);
    }
    expect(existsSync(join(process.cwd(), 'public', 'og', 'default.png'))).toBe(true);
  });
});
