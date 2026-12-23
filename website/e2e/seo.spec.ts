import { BLOG_ENABLED } from '../site/flags';
import { expect, test } from '@playwright/test';
import { watchViolations } from './helpers';

// The discovery files are served with a usable content type, and pages carry their metadata and one JSON-LD
// block without a CSP violation. Content rules are checked on out/ by scripts/check-seo.mjs.
const FILES: [string, RegExp][] = [
  ['/robots.txt', /text\/plain/],
  ['/sitemap.xml', /xml/],
  ['/llms.txt', /text\/plain/],
  ['/llms-full.txt', /text\/plain/],
  ['/.well-known/security.txt', /text\/plain/],
  ['/raw/home.md', /markdown/],
  ['/raw/faq.md', /markdown/],
  ['/raw/start/install.md', /markdown/],
  ['/og/default.png', /image\/png/],
  ['/manifest.webmanifest', /manifest\+json|json/],
];

for (const [path, type] of FILES) {
  test(`${path} is served`, async ({ request }) => {
    const r = await request.get(path);
    expect(r.status()).toBe(200);
    expect(r.headers()['content-type']).toMatch(type);
  });
}

test('robots.txt names the sitemap and llms.txt starts with the H1', async ({ request }) => {
  expect(await (await request.get('/robots.txt')).text()).toMatch(/^Sitemap: https?:\/\/.+\/sitemap\.xml$/m);
  expect((await (await request.get('/llms.txt')).text()).split('\n')[0]).toBe('# Seyal');
});

for (const path of ['/', '/faq/', '/docs/start/install/', ...(BLOG_ENABLED ? ['/blog/why-the-window-is-only-a-client/'] : [])]) {
  test(`${path}: metadata, one JSON-LD block, no violation`, async ({ page }) => {
    const watch = await watchViolations(page);
    await page.goto(path);
    await expect(page.locator('link[rel=canonical]')).toHaveAttribute('href', /^https?:\/\/.+\/$/);
    await expect(page.locator('meta[property="og:image"]')).toHaveAttribute('content', /\/og\/[a-z]+\.png$/);
    await expect(page.locator('meta[name=robots]')).toHaveAttribute('content', 'index, follow');
    const blocks = await page.locator('script[type="application/ld+json"]').allTextContents();
    expect(blocks).toHaveLength(1);
    expect(JSON.parse(blocks[0] ?? '')['@context']).toBe('https://schema.org');
    expect(await watch.violations()).toEqual([]);
    expect(watch.errors).toEqual([]);
  });
}

test('the 404 page is noindex', async ({ page }) => {
  const r = await page.goto('/no-such-page/');
  expect(r?.status()).toBe(404);
  await expect(page.locator('meta[name=robots]').first()).toHaveAttribute('content', /noindex/);
});
