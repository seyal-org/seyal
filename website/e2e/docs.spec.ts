import { BLOG_ENABLED } from '../site/flags';
import AxeBuilder from '@axe-core/playwright';
import { expect, test } from '@playwright/test';
import { gotoReady, storePrefs, watchViolations } from './helpers';

const DOCS = '/docs/reference/cli/';
const POST = '/blog/why-the-window-is-only-a-client/';

test.describe('docs without JavaScript', () => {
  test.use({ javaScriptEnabled: false });

  test('a docs page is complete server-rendered HTML with one h1 and every landmark', async ({ page }) => {
    await page.goto(DOCS);
    await expect(page.locator('h1')).toHaveCount(1);
    await expect(page.locator('h1')).toHaveText('CLI reference');
    await expect(page.getByRole('navigation', { name: 'Docs' })).toBeVisible();
    await expect(page.getByRole('navigation', { name: 'Breadcrumb' })).toBeVisible();
    await expect(page.getByRole('complementary', { name: 'On this page' })).toBeVisible();
    await expect(page.getByRole('navigation', { name: 'Previous and next pages' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Edit this page on GitHub' })).toHaveAttribute('href', /github\.com\/seyal-org\/seyal\/edit\/main\/website\/src\/content\/docs\/reference\/cli\.md$/);
    await expect(page.locator('pre.code').first()).toHaveAttribute('tabindex', '0');
    await expect(page.locator('link[rel="alternate"][type="text/markdown"]')).toHaveAttribute('href', /\/raw\/reference\/cli\.md$/);
    // The sidebar is open without JavaScript, so every docs page is reachable.
    expect(await page.locator('nav[aria-label="Docs"] a').count()).toBeGreaterThan(35);
  });

  test('asides render as notes on the docs home', async ({ page }) => {
    await page.goto('/docs/');
    await expect(page.locator('aside.callout[role="note"]').first()).toContainText('No public release');
    await expect(page.locator('main')).not.toContainText('The current release is');
  });
});

test.describe('docs navigation', () => {
  test('sidebar, previous/next, breadcrumbs and on-this-page work together', async ({ page }) => {
    await gotoReady(page, DOCS);
    const nav = page.getByRole('navigation', { name: 'Docs' });
    await expect(nav.getByRole('link', { name: 'CLI reference' }).last()).toHaveAttribute('aria-current', 'page');
    await page.getByRole('navigation', { name: 'Previous and next pages' }).getByRole('link', { name: /Socket API/ }).click();
    await expect(page).toHaveURL(/\/docs\/reference\/socket-api\/$/);
    await expect(page.locator('h1')).toHaveText('Socket API');
    await expect(page.getByRole('navigation', { name: 'Breadcrumb' })).toContainText('Docs');
    await expect(page.getByRole('navigation', { name: 'Breadcrumb' })).toContainText('Reference');
    // On this page: a link scrolls to its heading and the scrollspy (lazy chunk) marks it.
    const toc = page.getByRole('complementary', { name: 'On this page' });
    const links = toc.getByRole('link');
    expect(await links.count()).toBeGreaterThan(2);
    const last = links.last();
    const id = (await last.getAttribute('href'))?.slice(1) ?? '';
    await last.click();
    await expect(page.locator(`[id="${id}"]`)).toBeInViewport();
    await expect(last).toHaveAttribute('aria-current', 'location');
  });

  test('heading anchors keep the ids Starlight produced', async ({ page }) => {
    await gotoReady(page, '/docs/terminal/layout/');
    await expect(page.locator('h2[id="move-a-running-terminal"]')).toHaveCount(1);
  });

  test('copy as Markdown puts the page twin on the clipboard', async ({ page, context }) => {
    await context.grantPermissions(['clipboard-read', 'clipboard-write']);
    await gotoReady(page, DOCS);
    await page.getByRole('button', { name: 'Copy as Markdown' }).click();
    await expect(page.getByRole('status').filter({ hasText: 'Markdown copied.' })).toBeVisible();
    expect(await page.evaluate(() => navigator.clipboard.readText())).toMatch(/^# CLI reference\n\n/);
    await page.getByRole('button', { name: 'Copy for your agent' }).click();
    expect(await page.evaluate(() => navigator.clipboard.readText())).toMatch(/^Read http:\/\/127\.0\.0\.1:\d+\/raw\/reference\/cli\.md and help me with "CLI reference"\. Ask before installing anything\.$/);
  });
});

test.describe('code blocks', () => {
  test('every block has a Copy button that puts its text on the clipboard', async ({ page, context }) => {
    await context.grantPermissions(['clipboard-read', 'clipboard-write']);
    await gotoReady(page, DOCS);
    const blocks = page.locator('article pre');
    const n = await blocks.count();
    expect(n).toBeGreaterThan(0);
    await expect(page.getByRole('button', { name: 'Copy this code' })).toHaveCount(n);
    const first = blocks.first();
    const expected = ((await first.locator('code').textContent()) ?? '').replace(/\n$/, '');
    await first.hover();
    await page.getByRole('button', { name: 'Copy this code' }).first().click();
    await expect(page.getByRole('button', { name: 'Copy this code' }).first()).toHaveText('Copied');
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(expected);
  });
});

test.describe('docs on a phone', () => {
  test.use({ viewport: { width: 390, height: 800 } });
  test('the sidebar starts collapsed and opens on tap, with no horizontal scroll', async ({ page }) => {
    await gotoReady(page, DOCS);
    const nav = page.getByRole('navigation', { name: 'Docs' });
    await expect(nav).toBeHidden();
    await page.getByText(/Docs pages: CLI reference/).click();
    // The group holding this page is open; the others open on tap.
    await expect(nav.getByRole('link', { name: 'Socket API' })).toBeVisible();
    await expect(nav.getByRole('link', { name: 'Install Seyal' })).toBeHidden();
    await nav.getByText('Start here', { exact: true }).click();
    await expect(nav.getByRole('link', { name: 'Install Seyal' })).toBeVisible();
    await page.getByText(/Docs pages: CLI reference/).click();
    await expect(nav).toBeHidden();
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  });
});

test.describe('layout stability', () => {
  for (const width of [390, 1440]) {
    test(`cumulative layout shift stays at or below 0.02 on a docs page at ${width}px`, async ({ page }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.addInitScript(() => {
        const w = window as unknown as { __cls: number };
        w.__cls = 0;
        new PerformanceObserver((list) => {
          for (const e of list.getEntries() as unknown as { value: number; hadRecentInput: boolean }[]) if (!e.hadRecentInput) w.__cls += e.value;
        }).observe({ type: 'layout-shift', buffered: true });
      });
      await gotoReady(page, '/docs/reference/cli/');
      await page.waitForTimeout(1500);
      expect(await page.evaluate(() => (window as unknown as { __cls: number }).__cls)).toBeLessThanOrEqual(0.02);
    });
  }
});

test.describe('search', () => {
  test('loads nothing from Pagefind until a query is typed, then finds docs pages and headings', async ({ page }) => {
    const requests: string[] = [];
    page.on('request', (r) => requests.push(r.url()));
    await gotoReady(page, '/docs/');
    await page.keyboard.press('Control+k');
    const dialog = page.getByRole('dialog', { name: 'Jump to anything' });
    await expect(dialog).toBeVisible();
    expect(requests.filter((u) => u.includes('/pagefind/'))).toEqual([]);
    await page.getByRole('combobox').fill('worktree');
    const docOption = dialog.getByRole('option').filter({ hasText: 'Docs' }).first();
    await expect(docOption).toBeVisible();
    expect(requests.some((u) => u.includes('/pagefind/pagefind.js'))).toBe(true);
    expect(requests.every((u) => new URL(u).origin === new URL(page.url()).origin)).toBe(true);
    // The query is never part of a URL.
    expect(requests.some((u) => u.includes('worktree'))).toBe(false);
    // Keyboard only: arrow to a docs result and Enter navigates.
    // Heading results carry the heading text only (the anchor's '#' is not indexed).
    for (const t of await dialog.getByRole('option').allTextContents()) expect(t).not.toMatch(/#/);
    await page.getByRole('combobox').press('ArrowDown');
    const text = (await dialog.getByRole('option', { selected: true }).textContent()) ?? '';
    await page.getByRole('combobox').press('Enter');
    await expect(page).toHaveURL(/\/docs\//);
    expect(text.length).toBeGreaterThan(0);
  });

  test('pages still match with no docs hit', async ({ page }) => {
    await gotoReady(page, '/');
    await page.keyboard.press('Control+k');
    await page.getByRole('combobox').fill('changelog');
    await expect(page.getByRole('dialog').getByRole('option', { name: /Changelog/ })).toBeVisible();
  });
});

test.describe('legacy URLs and twins', () => {
  test('an old Starlight URL is a stub that lands on the new page', async ({ page, request }) => {
    const stub = await request.get('/terminal/layout/');
    expect(stub.status()).toBe(200);
    const html = await stub.text();
    expect(html).toContain('http-equiv="refresh" content="0;url=/docs/terminal/layout/"');
    expect(html).toContain('rel="canonical"');
    expect(html).toContain('noindex');
    await page.goto('/terminal/layout/');
    await expect(page).toHaveURL(/\/docs\/terminal\/layout\/$/);
    await expect(page.locator('h1')).toHaveText(/Layouts|layout/i);
  });

  test('the stub keeps the #fragment and runs within its own CSP', async ({ page }) => {
    const watch = await watchViolations(page);
    await page.goto('/terminal/layout/#move-a-running-terminal');
    await expect(page).toHaveURL(/\/docs\/terminal\/layout\/#move-a-running-terminal$/);
    expect(await watch.violations()).toEqual([]);
  });

  test('the Markdown twins answer at the old raw paths', async ({ request }) => {
    for (const [path, title] of [['/raw/index.md', '# Seyal documentation'], ['/raw/agents/agent-guide.md', '# Agent guide'], ['/raw/agents.md', '# Agents']] as const) {
      const res = await request.get(path);
      expect(res.status(), path).toBe(200);
      expect(res.headers()['content-type']).toContain('text/markdown');
      expect(await res.text()).toMatch(new RegExp(`^${title}\\n\\n`));
    }
  });
});

test.describe('blog', () => {
  test.skip(!BLOG_ENABLED, 'BLOG_ENABLED is off: the blog is not built (site/flags.ts)');
  test('index features the post, the post cites its sources and the feed is valid Atom', async ({ page, request }) => {
    await gotoReady(page, '/blog/');
    await expect(page.locator('h1')).toHaveText('Blog');
    await page.getByRole('link', { name: 'Why the window is only a client' }).click();
    await expect(page).toHaveURL(new RegExp(`${POST}$`));
    await expect(page.locator('h1')).toHaveText('Why the window is only a client');
    await expect(page.locator('main').getByText(/^Checked against commit 9bdcb38be$/)).toBeVisible();
    const sources = page.getByRole('region', { name: 'Sources' }).getByRole('link');
    await expect(sources).toHaveCount(4);
    await expect(sources.first()).toHaveAttribute('href', /github\.com\/seyal-org\/seyal\/blob\/main\/docs\/service\.md$/);
    const feed = await request.get('/blog/feed.xml');
    expect(feed.status()).toBe(200);
    expect(feed.headers()['content-type']).toContain('application/atom+xml');
    const xml = await feed.text();
    const ok = await page.evaluate((text) => {
      const doc = new DOMParser().parseFromString(text, 'application/xml');
      return !doc.querySelector('parsererror') && doc.documentElement.localName === 'feed' && doc.getElementsByTagName('entry').length === 1;
    }, xml);
    expect(ok).toBe(true);
    await expect(page.locator('link[rel="alternate"][type="application/atom+xml"]')).toHaveAttribute('href', /\/blog\/feed\.xml$/);
  });
});

test.describe('csp and accessibility', () => {
  for (const route of ['/docs/', DOCS, '/docs/terminal/layout/', ...(BLOG_ENABLED ? ['/blog/', POST] : [])]) {
    test(`no CSP violations or errors on ${route}`, async ({ page }) => {
      const watch = await watchViolations(page);
      await gotoReady(page, route);
      await expect.poll(() => watch.violations()).toEqual([]);
      expect(watch.errors).toEqual([]);
    });
    for (const theme of ['dark', 'light'] as const) {
      for (const width of [390, 1440] as const) {
        test(`axe: ${route} ${theme} ${width}px`, async ({ page }) => {
          await page.setViewportSize({ width, height: 900 });
          await storePrefs(page, { theme });
          await gotoReady(page, route);
          const results = await new AxeBuilder({ page }).analyze();
          expect(results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(' | ')}`)).toEqual([]);
        });
      }
    }
  }
});
