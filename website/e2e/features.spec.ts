import AxeBuilder from '@axe-core/playwright';
import { expect, test } from '@playwright/test';
import { docTitle } from '../site/docs-content.ts';
import { FEATURES } from '../site/features.ts';
import { FEATURE_GROUPS } from '../site/feature-groups.ts';
import { gotoReady, storePrefs, watchViolations } from './helpers';

const WIDTHS = [390, 1440] as const;
const SHOT_DIR = process.env.FEATURE_SHOTS;

test.describe('features without JavaScript', () => {
  test.use({ javaScriptEnabled: false });
  test('every feature, status, docs link and final transcript is in the HTML', async ({ page, request }) => {
    await page.goto('/features/');
    await expect(page.getByRole('heading', { level: 1 })).toContainText('Features.');
    await expect(page.getByRole('heading', { level: 2 })).toHaveCount(FEATURE_GROUPS.length);
    await expect(page.getByRole('heading', { level: 3 })).toHaveCount(FEATURES.length);
    for (const f of FEATURES) {
      const sec = page.locator(`details#${f.id}`);
      await expect(sec).toBeVisible();
      if (f.claim) await expect(sec.locator(`[data-claim="${f.claim}"]`)).toBeVisible();
      else await expect(sec.locator('[data-claim]')).toHaveCount(0);
      await sec.locator('summary').click(); // native, no script
      await expect(sec.getByRole('link', { name: docTitle(f.docsPath), exact: true }).first()).toHaveAttribute('href', new RegExp(`^/docs/.+/$`));
    }
    const persist = page.locator('[data-demo="persist"]');
    await expect(persist).toContainText('export SEYAL_QUICKSTART=ready');
    await expect(persist).toContainText('Close the window with the red close button');
    await expect(persist).toContainText('Sample transcript');
    await expect(page.locator('#safety')).toContainText('"confirm":true');
    await expect(page.locator('#platforms').getByRole('row', { name: /Windows/ })).toContainText('Unsupported.');
    const html = await (await request.get('/features/')).text();
    expect(html).not.toMatch(/\sstyle="/);
  });
});

const PLAY = /^(Play|Replay)$/;
/** A feature's detail sits in a row that starts closed: open it before using what is inside. */
async function openRow(page: import('@playwright/test').Page, id: string) {
  const row = page.locator(`details#${id}`);
  if ((await row.getAttribute('open')) === null) await row.locator('summary').click();
  await expect(row).toHaveAttribute('open', '');
}
// Below 820 px nothing autoplays, so a test can start a preview by hand and know nothing else is moving.
const MANUAL = { width: 800, height: 900 } as const;

test.describe('previews', () => {
  test.use({ viewport: MANUAL });

  test('Play types the transcript, Skip jumps to the end, Copy copies the commands', async ({ page, context }) => {
    await context.grantPermissions(['clipboard-read', 'clipboard-write']);
    await storePrefs(page, { motion: 'on' });
    await gotoReady(page, '/features/');
    await openRow(page, 'persistence');
    const demo = page.locator('[data-demo="persist"]');
    const term = demo.locator('[data-pane="main"]');
    await expect(term).toContainText('ready');
    await expect(demo.getByRole('button', { name: 'Play' })).toBeVisible();
    await demo.getByRole('button', { name: PLAY }).click();
    await expect(demo).toHaveAttribute('data-playing', 'true');
    await expect(term).not.toContainText('Close the window with the red close button');
    await demo.getByRole('button', { name: 'Skip to the end' }).click();
    await expect(demo).not.toHaveAttribute('data-playing', 'true');
    await expect(term).toContainText('Close the window with the red close button');
    await expect(demo.getByRole('button', { name: 'Replay' })).toBeVisible();
    await demo.getByRole('button', { name: 'Copy commands' }).click();
    await expect(demo.getByRole('status')).toHaveText('Copied');
    expect(await page.evaluate(() => navigator.clipboard.readText())).toContain('export SEYAL_QUICKSTART=ready');
  });

  test('a played preview ends on the documented token flow', async ({ page }) => {
    await storePrefs(page, { motion: 'on' });
    await gotoReady(page, '/features/');
    await openRow(page, 'safety');
    const demo = page.locator('[data-demo="safety"]');
    await demo.getByRole('button', { name: PLAY }).click();
    await expect(demo).toHaveAttribute('data-playing', 'true');
    // The hidden copy that reserves the height is aria-hidden and not a [data-pane]; read the live terminal.
    const term = demo.locator('[data-pane="zsh"]');
    await expect(term).not.toContainText('"confirm":true');
    await expect(demo).not.toHaveAttribute('data-playing', 'true', { timeout: 30_000 });
    await expect(term).toContainText('"confirm":true');
    await expect(term).toContainText('Review the actions, targets, and expiration before repeating the request');
  });

  test('the agent list changes state while it plays and shows the bell count', async ({ page }) => {
    await storePrefs(page, { motion: 'on' });
    await gotoReady(page, '/features/');
    await openRow(page, 'attention');
    const needs = page.locator('[data-demo="needs"]');
    await expect(needs.getByText('Blocked', { exact: true })).toBeVisible();
    await needs.getByRole('button', { name: PLAY }).click();
    await expect(needs.getByText('Blocked', { exact: true })).toHaveCount(0);
    await expect(needs.getByText('Blocked', { exact: true })).toBeVisible({ timeout: 20_000 });
    await expect(needs.getByText('Bell')).toBeVisible();
  });

  test('with Motion off, Play shows the final state at once', async ({ page }) => {
    await storePrefs(page, { motion: 'off' });
    await gotoReady(page, '/features/');
    await openRow(page, 'handover');
    const demo = page.locator('[data-demo="handover"]');
    await demo.getByRole('button', { name: PLAY }).click();
    await expect(demo).not.toHaveAttribute('data-playing', 'true');
    await expect(demo).toContainText('"satisfied": true');
  });

  test('switching Motion off stops a preview that is playing, on its final state', async ({ page }) => {
    await storePrefs(page, { motion: 'on' });
    await gotoReady(page, '/features/');
    await openRow(page, 'handover');
    const demo = page.locator('[data-demo="handover"]');
    await demo.getByRole('button', { name: PLAY }).click();
    await expect(demo).toHaveAttribute('data-playing', 'true');
    const term = demo.locator('[data-pane="ctl"]');
    await expect(term).not.toContainText('"satisfied": true');
    await page.getByRole('button', { name: 'Motion' }).click();
    await expect(page.locator('html')).toHaveAttribute('data-motion', 'off');
    await expect(demo).not.toHaveAttribute('data-playing', 'true');
    await expect(term).toContainText('"satisfied": true');
    await page.waitForTimeout(1500); // nothing resumes
    await expect(demo).not.toHaveAttribute('data-playing', 'true');
  });

  test('table of contents anchors reach every feature', async ({ page }) => {
    await gotoReady(page, '/features/');
    const toc = page.getByRole('navigation', { name: 'Features' });
    await expect(toc.getByRole('link')).toHaveCount(FEATURE_GROUPS.length);
    await toc.getByRole('link', { name: 'Where it stands' }).click();
    await expect(page).toHaveURL(/#proof$/);
    await expect(page.locator('#proof')).toBeInViewport();
  });

  test('screenshots link to the full image and offer three sizes', async ({ page }) => {
    await gotoReady(page, '/features/');
    await openRow(page, 'attention');
    const img = page.locator('#attention figure img').first();
    await expect(img).toHaveAttribute('srcset', /-640\.jpg 640w, .*-1280\.jpg 1280w, .*-1920\.jpg 1920w/);
    await expect(page.locator('#attention figure a').first()).toHaveAttribute('href', /-1920\.jpg$/);
  });

  test('idle: no animation frames are scheduled once the page has loaded', async ({ page }) => {
    await page.addInitScript(() => {
      const w = window as unknown as { __raf: number };
      w.__raf = 0;
      const raf = window.requestAnimationFrame.bind(window);
      window.requestAnimationFrame = (cb) => raf((t) => ((w.__raf += 1), cb(t)));
    });
    await gotoReady(page, '/features/');
    await page.waitForTimeout(500);
    await page.evaluate(() => ((window as unknown as { __raf: number }).__raf = 0));
    await page.waitForTimeout(2500);
    expect(await page.evaluate(() => (window as unknown as { __raf: number }).__raf)).toBe(0);
  });
});

test.describe('plays once on first view (wide screen, Motion on)', () => {
  test.use({ viewport: { width: 1440, height: 900 } });

  test('a preview plays when it scrolls into view, once, then offers Replay', async ({ page }) => {
    await storePrefs(page, { motion: 'on' });
    await gotoReady(page, '/features/');
    await openRow(page, 'persistence');
    const demo = page.locator('[data-demo="persist"]');
    await demo.scrollIntoViewIfNeeded();
    await expect(demo).toHaveAttribute('data-played', 'true');
    await expect(demo).toHaveAttribute('data-playing', 'true');
    await expect(demo).not.toHaveAttribute('data-playing', 'true', { timeout: 30_000 });
    await expect(demo.getByRole('button', { name: 'Replay' })).toBeVisible();
    await page.locator('#proof').scrollIntoViewIfNeeded();
    await demo.scrollIntoViewIfNeeded();
    await page.waitForTimeout(800);
    await expect(demo).not.toHaveAttribute('data-playing', 'true');
  });

  test('a preview far below the fold has not started', async ({ page }) => {
    await storePrefs(page, { motion: 'on' });
    await gotoReady(page, '/features/');
    await expect(page.locator('[data-demo="headless"]')).not.toHaveAttribute('data-played', 'true');
  });

  test('with Motion off nothing autoplays and the button says Play', async ({ page }) => {
    await storePrefs(page, { motion: 'off' });
    await gotoReady(page, '/features/');
    await openRow(page, 'persistence');
    const demo = page.locator('[data-demo="persist"]');
    await demo.scrollIntoViewIfNeeded();
    await page.waitForTimeout(800);
    await expect(demo).not.toHaveAttribute('data-played', 'true');
    await expect(demo.getByRole('button', { name: 'Play' })).toBeVisible();
    await expect(demo).toContainText('Close the window with the red close button');
  });
});

test.describe('csp', () => {
  for (const theme of ['dark', 'light']) {
    test(`no violations or console errors, a full replay included (${theme})`, async ({ page }) => {
      await storePrefs(page, { theme, motion: 'on' });
      const w = await watchViolations(page);
      await gotoReady(page, '/features/');
      await openRow(page, 'keyboard-layout');
      await page.locator('[data-demo="keys"]').scrollIntoViewIfNeeded(); // autoplays on a wide screen
      await expect(page.locator('[data-demo="keys"]')).toHaveAttribute('data-playing', 'true');
      await page.waitForTimeout(1500);
      await page.locator('[data-demo="keys"]').getByRole('button', { name: 'Skip to the end' }).click();
      expect(await w.violations()).toEqual([]);
      expect(w.errors).toEqual([]);
    });
  }
});

test.describe('axe', () => {
  for (const theme of ['dark', 'light']) {
    for (const width of WIDTHS) {
      test(`/features/ ${theme} ${width}px has no violations`, async ({ page }) => {
        await storePrefs(page, { theme });
        await page.setViewportSize({ width, height: 900 });
        await gotoReady(page, '/features/');
        await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
        const result = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa']).analyze();
        expect(result.violations).toEqual([]);
      });
    }
  }

  test('a running preview has no violations (light, 390px)', async ({ page }) => {
    await storePrefs(page, { theme: 'light', motion: 'on' });
    await page.setViewportSize({ width: 390, height: 900 });
    await gotoReady(page, '/features/');
    await openRow(page, 'attention');
    await page.locator('[data-demo="needs"]').getByRole('button', { name: PLAY }).click();
    await page.waitForTimeout(1200);
    const result = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag22aa']).analyze();
    expect(result.violations).toEqual([]);
  });

  test('target sizes: buttons and anchors are at least 24px', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 900 });
    await gotoReady(page, '/features/');
    const small = await page.locator('main button, main nav a').evaluateAll((els) =>
      els.map((e) => e.getBoundingClientRect()).filter((r) => r.width < 24 || r.height < 24).length,
    );
    expect(small).toBe(0);
  });
});

test.describe('screenshots', () => {
  test.skip(!SHOT_DIR, 'set FEATURE_SHOTS=<dir> to write review screenshots (not baselines)');
  for (const theme of ['dark', 'light']) {
    for (const width of [390, 768, 1440]) {
      test(`${theme} ${width}`, async ({ page }) => {
        await storePrefs(page, { theme, motion: 'off' });
        await page.setViewportSize({ width, height: 900 });
        await gotoReady(page, '/features/');
        await page.evaluate(async () => {
          for (const i of Array.from(document.images)) { i.loading = 'eager'; await i.decode().catch(() => undefined); }
        });
        // A full page is taller than the browser can capture in one texture; take the page head and chosen sections.
        await page.screenshot({ path: `${SHOT_DIR}/features-${theme}-${width}-top.png` });
        for (const id of FEATURE_GROUPS.map((g) => g.id)) {
          await page.locator(`#${id}`).screenshot({ path: `${SHOT_DIR}/features-${theme}-${width}-${id}.png` });
        }
      });
    }
  }
});
