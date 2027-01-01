import AxeBuilder from '@axe-core/playwright';
import { expect, test } from '@playwright/test';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { FAQ } from '../site/faq.ts';
import { SECURITY_POINTS } from '../site/security-points.ts';
import { gotoReady, storePrefs, watchViolations } from './helpers';

const ROUTES = ['/download/', '/changelog/', '/security/', '/faq/', '/about/'] as const;
const THEMES = ['dark', 'light'] as const;
const WIDTHS = [390, 1440] as const;

// Rows are asserted for the public release state pinned by this build.
const releasesFile = join(process.cwd(), 'site', 'generated', 'releases.json');
const releases = existsSync(releasesFile)
  ? (JSON.parse(readFileSync(releasesFile, 'utf8')) as { releases: { tag: string; state: string }[] })
  : { releases: [] };
const isPublic = releases.releases.some((r) => r.state === 'beta' || r.state === 'stable');

test.describe('information pages without JavaScript', () => {
  test.use({ javaScriptEnabled: false });

  for (const route of ROUTES) {
    test(`${route} has one h1, headings and content`, async ({ page }) => {
      const res = await page.goto(route);
      expect(res?.status()).toBe(200);
      await expect(page.locator('h1')).toHaveCount(1);
      expect(await page.locator('main h2, main h3').count()).toBeGreaterThan(0);
    });
  }

  test('download says there is no public release and shows no install line', async ({ page }) => {
    test.skip(isPublic, 'a public release exists in this build');
    await page.goto('/download/');
    await expect(page.getByRole('heading', { name: /No public release yet/ })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Follow releases' })).toBeVisible();
    await expect(page.getByRole('heading', { name: 'Build from source' })).toBeVisible();
    await expect(page.getByText(/brew install|SHA256SUMS|shasum/)).toHaveCount(0);
  });

  test('public beta names its app and command beside the install command', async ({ page }) => {
    test.skip(!isPublic, 'no public release exists in this build');
    await page.goto('/download/');
    const beta = page.locator('section').filter({ has: page.getByRole('heading', { name: /Beta (\(secondary\) )?v/ }) }).first();
    await expect(beta.getByText(/early build for feedback/)).toBeVisible();
    await expect(beta.getByText(/brew install --cask/)).toBeVisible();
  });

  test('changelog lists every tag of this build with its state', async ({ page }) => {
    await page.goto('/changelog/');
    for (const r of releases.releases) await expect(page.getByRole('heading', { name: new RegExp(r.tag) })).toBeVisible();
    await expect(page.getByRole('heading', { name: /Shareable agent teams/ })).toBeVisible();
  });

  test('faq shows every question and answer', async ({ page }) => {
    await page.goto('/faq/');
    for (const f of FAQ) await expect(page.getByRole('heading', { name: f.question, exact: true })).toBeVisible();
    await expect(page.getByText('Yes. The Download page lists the current release and how to verify it.')).toBeVisible();
  });

  test('security shows all twelve points and the report link', async ({ page }) => {
    await page.goto('/security/');
    await expect(page.locator('ol > li')).toHaveCount(SECURITY_POINTS.length);
    await expect(page.getByRole('link', { name: 'Report privately' })).toHaveAttribute('href', /security\/advisories\/new/);
    await expect(page.getByRole('link', { name: 'Repository security policy' })).toBeVisible();
  });

  test('about names the licence and the meaning of the name', async ({ page }) => {
    await page.goto('/about/');
    await expect(page.getByText('Seyal means action')).toBeVisible();
    await expect(page.getByRole('link', { name: 'Apache License 2.0' })).toBeVisible();
  });
});

test.describe('built HTML', () => {
  test('no page carries an install command, archive link or inline style while no release is public', async () => {
    test.skip(isPublic, 'a public release exists in this build');
    const out = join(process.cwd(), 'out');
    for (const route of ROUTES) {
      const html = readFileSync(join(out, route, 'index.html'), 'utf8');
      expect(html, route).not.toMatch(/brew (install|upgrade)|--cask|SHA256SUMS|shasum|releases\/download|\.zip\b/i);
      expect(html, route).not.toMatch(/<[a-z][^>]*\sstyle="/);
    }
  });
});

for (const route of ROUTES) {
  for (const theme of THEMES) {
    for (const width of WIDTHS) {
      test(`axe, csp and no overflow: ${route} ${theme} ${width}px`, async ({ page }) => {
        await page.setViewportSize({ width, height: 900 });
        await storePrefs(page, { theme });
        const watch = await watchViolations(page);
        await gotoReady(page, route);
        await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
        const results = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa']).analyze();
        expect(results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(' | ')}`)).toEqual([]);
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
        expect(await watch.violations()).toEqual([]);
        expect(watch.errors).toEqual([]);
      });
    }
  }
}

test('reduced motion: pages hold no animation of their own', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await gotoReady(page, '/download/');
  const running = await page.evaluate(() => document.getAnimations().length);
  expect(running).toBe(0);
});
