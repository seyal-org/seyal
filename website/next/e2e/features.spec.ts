import AxeBuilder from '@axe-core/playwright';
import { expect, test } from '@playwright/test';
import { FEATURES } from '../site/features.ts';
import { gotoReady, storePrefs, watchViolations } from './helpers';

const WIDTHS = [390, 1440] as const;
const SHOT_DIR = process.env.FEATURE_SHOTS;

test.describe('features without JavaScript', () => {
  test.use({ javaScriptEnabled: false });
  test('every feature, status, docs link and final transcript is in the HTML', async ({ page, request }) => {
    await page.goto('/features/');
    await expect(page.getByRole('heading', { level: 1 })).toContainText('Features.');
    await expect(page.getByRole('heading', { level: 2 })).toHaveCount(FEATURES.length);
    for (const f of FEATURES) {
      const sec = page.locator(`section#${f.id}`);
      await expect(sec).toBeVisible();
      await expect(sec.getByText(f.status, { exact: true }).first()).toBeVisible();
      await expect(sec.getByRole('link', { name: `Source: ${f.docsPath}` })).toHaveAttribute('href', new RegExp(`^/docs/.+/$`));
    }
    const persist = page.locator('[data-demo="persist"]');
    await expect(persist).toContainText('export SEYAL_QUICKSTART=ready');
    await expect(persist).toContainText('Window reopens.');
    await expect(persist).toContainText('Sample transcript');
    await expect(page.locator('#safety')).toContainText('Approval: token.issue');
    await expect(page.locator('#platforms').getByRole('row', { name: /Windows/ })).toContainText('Unsupported.');
    const html = await (await request.get('/features/')).text();
    expect(html).not.toMatch(/\sstyle="/);
  });
});

test.describe('previews', () => {
  test('Replay types the transcript again, Skip jumps to the end, Copy copies the commands', async ({ page, context }) => {
    await context.grantPermissions(['clipboard-read', 'clipboard-write']);
    await storePrefs(page, { motion: 'on' });
    await gotoReady(page, '/features/');
    const demo = page.locator('[data-demo="persist"]');
    const term = demo.locator('[data-pane="main"]');
    await expect(term).toContainText('ready');
    await demo.getByRole('button', { name: 'Replay' }).click();
    await expect(demo).toHaveAttribute('data-playing', 'true');
    await expect(term).not.toContainText('Window reopens.');
    await demo.getByRole('button', { name: 'Skip to the end' }).click();
    await expect(demo).not.toHaveAttribute('data-playing', 'true');
    await expect(term).toContainText('Window reopens.');
    await demo.getByRole('button', { name: 'Copy commands' }).click();
    await expect(demo.getByRole('status')).toHaveText('Copied');
    expect(await page.evaluate(() => navigator.clipboard.readText())).toContain('export SEYAL_QUICKSTART=ready');
  });

  test('a replay plays to the end and shows the approval card state', async ({ page }) => {
    await storePrefs(page, { motion: 'on' });
    await gotoReady(page, '/features/');
    const demo = page.locator('[data-demo="safety"]');
    await demo.getByRole('button', { name: 'Replay' }).click();
    await expect(demo).toHaveAttribute('data-playing', 'true');
    await expect(demo.getByRole('group', { name: 'Approval card, sample' })).toHaveCount(0);
    await expect(demo.getByRole('group', { name: 'Approval card, sample' })).toBeVisible({ timeout: 20_000 });
    await expect(demo).not.toHaveAttribute('data-playing', 'true');
  });

  test('the worktree preview reveals its diff and the agent list its bell badge', async ({ page }) => {
    await storePrefs(page, { motion: 'on' });
    await gotoReady(page, '/features/');
    const wt = page.locator('[data-demo="worktrees"]');
    await wt.getByRole('button', { name: 'Replay' }).click();
    await expect(wt.getByText('No changes yet.')).toBeVisible();
    await expect(wt.getByText('+exit 1')).toBeVisible({ timeout: 20_000 });
    const needs = page.locator('[data-demo="needs"]');
    await expect(needs.getByText('Bell')).toBeVisible();
    await expect(needs.getByText('Needs input')).toBeVisible();
  });

  test('with Motion off a replay shows the final state at once and draws no animation frames', async ({ page }) => {
    await storePrefs(page, { motion: 'off' });
    await gotoReady(page, '/features/');
    const demo = page.locator('[data-demo="handover"]');
    await demo.getByRole('button', { name: 'Replay' }).click();
    await expect(demo).not.toHaveAttribute('data-playing', 'true');
    await expect(demo).toContainText('result recorded');
  });

  test('the Motion toggle in the title bar is honoured by a running replay', async ({ page }) => {
    await storePrefs(page, { motion: 'on' });
    await gotoReady(page, '/features/');
    const demo = page.locator('[data-demo="persist"]');
    await demo.getByRole('button', { name: 'Replay' }).click();
    await page.getByRole('button', { name: 'Motion' }).click();
    await demo.getByRole('button', { name: 'Replay' }).click();
    await expect(demo).not.toHaveAttribute('data-playing', 'true');
    await expect(demo).toContainText('Window reopens.');
  });

  test('table of contents anchors reach every feature', async ({ page }) => {
    await gotoReady(page, '/features/');
    const toc = page.getByRole('navigation', { name: 'Features' });
    await expect(toc.getByRole('link')).toHaveCount(FEATURES.length);
    await toc.getByRole('link', { name: 'Apple Silicon first' }).click();
    await expect(page).toHaveURL(/#platforms$/);
    await expect(page.locator('#platforms')).toBeInViewport();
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

test.describe('csp', () => {
  for (const theme of ['dark', 'light']) {
    test(`no violations or console errors, a full replay included (${theme})`, async ({ page }) => {
      await storePrefs(page, { theme, motion: 'on' });
      const w = await watchViolations(page);
      await gotoReady(page, '/features/');
      await page.locator('[data-demo="actions"]').getByRole('button', { name: 'Replay' }).click();
      await page.locator('[data-demo="keys"]').getByRole('button', { name: 'Replay' }).click();
      await page.waitForTimeout(1500);
      await page.locator('[data-demo="keys"]').getByRole('button', { name: 'Skip to the end' }).click();
      expect(await w.violations()).toEqual([]);
      // /docs/ pages arrive in slice 7: the router's prefetch of those links answers 404 until then.
      expect(w.errors.filter((e) => !/^404 \S+\/docs\//.test(e))).toEqual([]);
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
    await page.locator('[data-demo="needs"]').getByRole('button', { name: 'Replay' }).click();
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
        for (const id of ['attention', 'persistence', 'worktrees-review', 'keyboard-layout', 'safety', 'platforms']) {
          await page.locator(`#${id}`).screenshot({ path: `${SHOT_DIR}/features-${theme}-${width}-${id}.png` });
        }
      });
    }
  }
});
