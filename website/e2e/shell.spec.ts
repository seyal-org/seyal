import AxeBuilder from '@axe-core/playwright';
import { expect, test } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { gotoReady, reloadReady, storePrefs, watchViolations } from './helpers';

const WIDTHS = [390, 1440] as const;
const ROUTES = ['/', '/missing-page/'] as const;

test.describe('csp', () => {
  for (const route of ROUTES) {
    test(`no violations or console errors on ${route}, through palette and toggles`, async ({ page }) => {
      const watch = await watchViolations(page, route === '/' ? undefined : route);
      await gotoReady(page, route);
      await page.keyboard.press('Control+k');
      await expect(page.getByRole('dialog', { name: 'Jump to anything' })).toBeVisible();
      await page.keyboard.press('Escape');
      await page.getByRole('button', { name: 'Light theme' }).click();
      await page.getByRole('button', { name: 'Motion' }).click();
      await expect.poll(() => watch.violations()).toEqual([]);
      expect(watch.errors).toEqual([]);
    });
  }

  test('blocks an injected inline script', async ({ page }) => {
    const watch = await watchViolations(page);
    await gotoReady(page, '/');
    await page.evaluate(() => {
      const s = document.createElement('script');
      s.textContent = 'window.__pwned = true';
      document.head.appendChild(s);
    });
    expect(await page.evaluate(() => (window as unknown as { __pwned?: boolean }).__pwned)).toBeUndefined();
    await expect.poll(async () => (await watch.violations()).some((v) => v.startsWith('script-src'))).toBe(true);
  });

  test('every page loads scripts from its own origin only', async ({ page }) => {
    await gotoReady(page, '/');
    const srcs = await page.$$eval('script[src]', (els) => els.map((e) => (e as HTMLScriptElement).src));
    for (const s of srcs) expect(new URL(s).origin).toBe(new URL(page.url()).origin);
  });
});

test.describe('theme and motion', () => {
  test('persist across reloads', async ({ page }) => {
    await gotoReady(page, '/');
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
    await page.getByRole('button', { name: 'Light theme' }).click();
    await page.getByRole('button', { name: 'Motion' }).click();
    await reloadReady(page);
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
    await expect(page.locator('html')).toHaveAttribute('data-motion', 'off');
    await expect(page.getByRole('button', { name: 'Light theme' })).toHaveAttribute('aria-pressed', 'true');
    await expect(page.getByRole('button', { name: 'Motion' })).toHaveAttribute('aria-pressed', 'false');
  });

  test('first frame is already light: theme applies before any framework script runs', async ({ page }, testInfo) => {
    await storePrefs(page, { theme: 'light' });
    // Block every external script: only the inline head script can have set the theme.
    await page.route('**/*.js', (r) => r.abort());
    await page.addInitScript(() => {
      document.addEventListener('DOMContentLoaded', () => {
        (window as unknown as { __bg: string }).__bg = getComputedStyle(document.documentElement).backgroundColor;
      });
    });
    await page.goto('/');
    expect(await page.evaluate(() => (window as unknown as { __bg: string }).__bg)).toBe('rgb(241, 241, 244)');
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
    await testInfo.attach('first-frame-light', { body: await page.screenshot(), contentType: 'image/png' });
  });

  test('motion follows the OS setting until the visitor chooses', async ({ browser }) => {
    const ctx = await browser.newContext({ reducedMotion: 'reduce' });
    const page = await ctx.newPage();
    await gotoReady(page, '/');
    await expect(page.locator('html')).toHaveAttribute('data-motion', 'off');
    await page.getByRole('button', { name: 'Motion' }).click();
    await reloadReady(page);
    await expect(page.locator('html')).toHaveAttribute('data-motion', 'on');
    await ctx.close();
  });
});

test.describe('palette', () => {
  test('opens, filters, navigates with the keyboard, closes and returns focus', async ({ page }) => {
    await gotoReady(page, '/security/');
    const pill = page.getByRole('banner').getByRole('button', { name: 'Search', exact: true });
    await pill.focus();
    await page.keyboard.press('Enter');
    const combo = page.getByRole('combobox');
    await expect(combo).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('dialog')).toBeHidden();
    await expect(pill).toBeFocused();

    await page.keyboard.press('/');
    await combo.fill('home');
    // Docs search may add results below the page match; the page match itself is exactly one.
    await expect(page.getByRole('option', { name: /^Home/ })).toHaveCount(1);
    await page.keyboard.press('Enter');
    await expect(page).toHaveURL(/127\.0\.0\.1:\d+\/$/);
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('The terminal that keeps your work running.');
  });

  test('selecting a page in the palette opens it', async ({ page }) => {
    await gotoReady(page, '/');
    await page.keyboard.press('Control+k');
    await page.getByRole('combobox').fill('changelog');
    await page.keyboard.press('Enter');
    await expect(page).toHaveURL(/\/changelog\/$/);
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
    await expect(page.getByRole('heading', { level: 1, name: 'Page not found' })).toHaveCount(0);
  });

  test('keeps Tab inside the dialog', async ({ page }) => {
    await gotoReady(page, '/');
    await page.keyboard.press('Control+k');
    await expect(page.getByRole('combobox')).toBeFocused();
    for (let i = 0; i < 5; i += 1) {
      await page.keyboard.press('Tab');
      expect(await page.evaluate(() => !!document.activeElement?.closest('[role=dialog]'))).toBe(true);
    }
  });
});

test.describe('keyboard and structure', () => {
  test('skip link is the first stop and moves focus to main', async ({ page }) => {
    await gotoReady(page, '/');
    await page.keyboard.press('Tab');
    const skip = page.getByRole('link', { name: 'Skip to content' });
    await expect(skip).toBeFocused();
    await expect(skip).toBeInViewport();
    await page.keyboard.press('Enter');
    await expect(page.locator('main#main')).toBeFocused();
  });

  test('every control is reachable by keyboard alone and shows a focus ring', async ({ page }) => {
    // The sample board autoplays when it scrolls into view and that would change the controls mid-walk: keep the
    // board's observer from ever firing in this test (the hero keeps its own).
    await page.addInitScript(() => {
      const Native = window.IntersectionObserver;
      window.IntersectionObserver = class extends Native {
        override observe(el: Element) {
          if (el instanceof Element && el.hasAttribute('data-board')) return;
          super.observe(el);
        }
      };
    });
    await gotoReady(page, '/');
    const seen: string[] = [];
    const expected = ['Seyal home', 'Features', 'Docs', 'Download', 'Search', 'Light theme', 'Motion', 'GitHub', 'Before and after divider', 'Play sample'];
    // Tab until every expected control has been reached (the order and the number of stops between them may change
    // as pages grow); the bound only stops a runaway loop.
    for (let i = 0; i < 80 && !expected.every((n) => seen.some((s) => s.includes(n))); i += 1) {
      await page.keyboard.press('Tab');
      const info = await page.evaluate(() => {
        const el = document.activeElement as HTMLElement;
        return {
          body: el === document.body,
          name: el.getAttribute('aria-label') ?? el.textContent?.trim() ?? '',
          outline: getComputedStyle(el).outlineStyle,
        };
      });
      // Focus must never fall back to the page: a control that disables itself under the cursor would do that.
      expect(info.body, `focus is on the body after Tab ${i + 1} (last: ${seen.at(-1)})`).toBe(false);
      seen.push(info.name);
      expect(info.outline, info.name).not.toBe('none');
    }
    for (const n of expected) {
      expect(seen.some((s) => s.includes(n)), `${n} reached by Tab`).toBe(true);
    }
  });

  test('has landmarks, lang, one h1 and a build pin', async ({ page }) => {
    await gotoReady(page, '/');
    await expect(page.locator('html')).toHaveAttribute('lang', 'en');
    for (const role of ['banner', 'main', 'contentinfo'] as const) await expect(page.getByRole(role)).toHaveCount(1);
    await expect(page.getByRole('navigation', { name: 'Primary' })).toBeVisible();
    await expect(page.getByRole('navigation', { name: 'Footer' })).toBeVisible();
    await expect(page.getByRole('heading', { level: 1 })).toHaveCount(1);
    const { buildCommit, releases } = JSON.parse(readFileSync(join(process.cwd(), 'site', 'generated', 'releases.json'), 'utf8')) as {
      buildCommit: string | null;
      releases: { tag: string; state: string }[];
    };
    const publicRelease = releases.find((release) => release.state === 'stable' || release.state === 'beta');
    const label = publicRelease?.tag ?? (buildCommit ? `main @ ${buildCommit}` : 'main');
    await expect(page.getByText(`Describes build: ${label}`, { exact: true })).toBeVisible();
  });

  test('targets are at least 44px and nothing overflows at 390px', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await gotoReady(page, '/');
    const names = ['Seyal home', 'Features', 'Docs', 'Download', 'Search', 'Light theme', 'Motion'];
    for (const name of names) {
      const box = await page
        .getByRole(name === 'Search' || name.includes('theme') || name === 'Motion' ? 'button' : 'link', {
          name,
          exact: true,
        })
        .first()
        .boundingBox();
      expect(box?.height ?? 0, name).toBeGreaterThanOrEqual(44);
      expect(box?.width ?? 0, name).toBeGreaterThanOrEqual(44);
    }
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  });

  for (const route of ['/', '/docs/', '/blog/', '/blog/why-the-window-is-only-a-client/', '/privacy/', '/missing-page/']) {
    test(`${route} keeps its text width on wide windows and never scrolls sideways`, async ({ page }) => {
      await page.setViewportSize({ width: 1600, height: 900 });
      await gotoReady(page, route);
      const h1 = page.locator('main h1').first();
      const width = async () => (await h1.boundingBox())?.width ?? 0;
      const at1600 = await width();
      expect(at1600).toBeGreaterThan(300);
      for (const w of [1880, 2560, 3440]) {
        await page.setViewportSize({ width: w, height: 900 });
        expect(await width(), `${w}px`).toBeGreaterThanOrEqual(at1600 - 1);
      }
      for (const w of [641, 700, 768, 860, 861, 1024]) {
        await page.setViewportSize({ width: w, height: 900 });
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), `${w}px`).toBe(true);
      }
    });
  }
});

test.describe('404', () => {
  test('serves the not-found page with status 404, noindex and a way out', async ({ page }) => {
    const res = await gotoReady(page, '/no/such/page/');
    expect(res?.status()).toBe(404);
    await expect(page.getByRole('heading', { level: 1, name: 'Page not found' })).toBeVisible();
    const robots = await page
      .locator('meta[name=robots]')
      .evaluateAll((els) => els.map((e) => e.getAttribute('content')));
    expect(robots.every((c) => /noindex/.test(c ?? ''))).toBe(true);
    await page.getByRole('main').getByRole('button', { name: 'Search', exact: true }).click();
    await expect(page.getByRole('dialog')).toBeVisible();
  });
});

test.describe('axe', () => {
  for (const route of ROUTES) {
    for (const theme of ['dark', 'light']) {
      for (const width of WIDTHS) {
        test(`${route} ${theme} ${width}px has no violations`, async ({ page }) => {
          await storePrefs(page, { theme });
          await page.setViewportSize({ width, height: 900 });
          await gotoReady(page, route);
          await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
          // A fade-in that is under way blends text into its background and axe would read that blend: wait until every finite
          // animation and transition has ended (looping ones never end and are left alone).
          await page.evaluate(async () => {
            for (let i = 0; i < 20; i++) {
              const running = document.getAnimations().filter((a) => a.effect?.getComputedTiming().iterations !== Infinity && a.playState === 'running');
              if (running.length === 0) return;
              await Promise.allSettled(running.map((a) => a.finished));
            }
          });
          const result = await new AxeBuilder({ page })
            .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
            .analyze();
          expect(result.violations).toEqual([]);
        });
      }
    }
  }

  for (const theme of ['dark', 'light']) {
    test(`palette open has no violations (${theme})`, async ({ page }) => {
      await storePrefs(page, { theme });
      await gotoReady(page, '/');
      await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
      await page.keyboard.press('Control+k');
      await expect(page.getByRole('combobox')).toBeFocused();
      await expect(page.getByRole('option').first()).toBeVisible();
      const result = await new AxeBuilder({ page }).analyze();
      expect(result.violations).toEqual([]);
    });
  }
});
