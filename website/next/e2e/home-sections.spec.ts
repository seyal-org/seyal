import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';
import { gotoReady as gotoReadyBase, storePrefs, watchViolations } from './helpers';

/** Navigate, wait for React, then for the hero's 3 s WebGL intro to finish so it does not compete for the CPU. */
async function gotoReady(page: Page, url: string) {
  const res = await gotoReadyBase(page, url);
  await page.locator('[data-hero-state="idle"]').waitFor({ state: 'attached', timeout: 30_000 });
  return res;
}

const row = (page: Page, id: string) => page.locator(`[data-row="${id}"]`);
const bring = (page: Page, id: string) => page.locator(`#${id}`).evaluate((e) => e.scrollIntoView({ block: 'start' }));
const deployWord = (page: Page) =>
  row(page, 'deploy').evaluate((r) =>
    [...r.querySelectorAll('[data-fl] .t b')]
      .map((b) => b.textContent || ' ')
      .join('')
      .trim(),
  );

test.describe('home sections without JavaScript', () => {
  test.use({ javaScriptEnabled: false });
  test('all copy, both compare panes, board words, captions and sized images are in the HTML', async ({ page }) => {
    await page.goto('/');
    await expect(page.getByRole('heading', { level: 2, name: 'Same work. Different terminal.' })).toBeVisible();
    await expect(page.getByRole('heading', { level: 2, name: 'Know which one needs you.' })).toBeVisible();
    await expect(page.getByRole('heading', { level: 2, name: 'The real app.' })).toBeVisible();
    await expect(page.getByRole('group', { name: /Before: a plain single-pane terminal/ })).toBeAttached();
    await expect(page.getByRole('img', { name: /Seyal on macOS/ })).toBeAttached();
    await expect(row(page, 'deploy').locator('.sr-only')).toHaveText('Needs input');
    await expect(row(page, 'tests').locator('.sr-only')).toHaveText('Succeeded');
    expect(await deployWord(page)).toBe('Needs input');
    await expect(row(page, 'deploy')).toHaveAttribute('data-state', 'needs');
    expect(await page.locator('#real-app figcaption').allTextContents()).toEqual([
      expect.stringMatching(/Synthetic sample, development build, commit [0-9a-f]{9}\./),
      expect.stringMatching(/Synthetic sample, development build, commit [0-9a-f]{9}\./),
    ]);
    // The divider and buttons that need JS are not shown (visibility hidden until data-ready).
    await expect(page.getByRole('slider')).toBeAttached();
    await expect(page.getByRole('button', { name: 'Replay sample' })).toBeHidden();
    // The hero's button reaches the section.
    await page.getByRole('link', { name: 'See the difference' }).click();
    await expect(page).toHaveURL(/#compare$/);
  });
});

test.describe('compare slider', () => {
  test('keyboard, drag and the Before/After buttons move one divider', async ({ page }) => {
    await gotoReady(page, '/');
    await bring(page, 'compare');
    const slider = page.getByRole('slider');
    await expect(slider).toHaveAttribute('aria-valuenow', '50');
    await slider.focus();
    await expect(slider).toBeFocused();
    await page.keyboard.press('ArrowRight');
    await expect(slider).toHaveAttribute('aria-valuenow', '55');
    await page.keyboard.press('PageDown');
    await expect(slider).toHaveAttribute('aria-valuenow', '35');
    await page.keyboard.press('End');
    await expect(slider).toHaveAttribute('aria-valuenow', '100');
    await expect(slider).toHaveAttribute('aria-valuetext', 'Before: a plain terminal');
    await page.keyboard.press('Home');
    await expect(slider).toHaveAttribute('aria-valuenow', '0');
    // Visible focus ring on the handle itself, at least 2 px.
    await slider.focus();
    const ring = await slider.evaluate((e) => ({
      s: getComputedStyle(e).outlineStyle,
      w: parseFloat(getComputedStyle(e).outlineWidth),
    }));
    expect(ring.s).toBe('solid');
    expect(ring.w).toBeGreaterThanOrEqual(2);

    // Drag with the mouse across the picture.
    const box = (await page.locator('[data-compare]').boundingBox())!;
    await page.mouse.move(box.x + box.width * 0.5, box.y + box.height * 0.5);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width * 0.8, box.y + box.height * 0.5, { steps: 5 });
    await page.mouse.up();
    const v = Number(await slider.getAttribute('aria-valuenow'));
    expect(v).toBeGreaterThan(75);
    expect(v).toBeLessThan(85);

    // Buttons animate to each end (about 0.9 s).
    await page.getByRole('button', { name: 'Before', exact: true }).click();
    await expect(slider).toHaveAttribute('aria-valuenow', '100', { timeout: 4000 });
    await expect(page.getByRole('button', { name: 'Before', exact: true })).toHaveAttribute('aria-pressed', 'true');
    await page.getByRole('button', { name: 'After', exact: true }).click();
    await expect(slider).toHaveAttribute('aria-valuenow', '0', { timeout: 4000 });
  });

  test('the picture does not hijack touch scrolling (touch-action pan-y) and the handle is at least 44 px wide', async ({
    page,
  }) => {
    await gotoReady(page, '/');
    const style = await page.locator('[data-compare]').evaluate((e) => getComputedStyle(e).touchAction);
    expect(style).toBe('pan-y');
    expect(await page.getByRole('slider').evaluate((e) => getComputedStyle(e).touchAction)).toBe('pan-y');
    const hb = (await page.getByRole('slider').boundingBox())!;
    expect(hb.width).toBeGreaterThanOrEqual(44);
    for (const name of ['Before', 'After']) {
      const b = (await page.getByRole('button', { name, exact: true }).boundingBox())!;
      expect(b.height).toBeGreaterThanOrEqual(44);
    }
  });

  test('motion off (toggle) shows both panes side by side with no divider', async ({ page }) => {
    await storePrefs(page, { motion: 'off' });
    await page.setViewportSize({ width: 1440, height: 900 });
    await gotoReady(page, '/');
    await bring(page, 'compare');
    await expect(page.getByRole('slider')).toBeHidden();
    const before = (await page.getByRole('group', { name: /Before: a plain/ }).boundingBox())!;
    const after = (await page.getByRole('img', { name: /Seyal on macOS/ }).boundingBox())!;
    expect(before.x + before.width).toBeLessThanOrEqual(after.x + 1);
    expect(before.width).toBeGreaterThan(400);
    expect(after.width).toBeGreaterThan(400);
  });
});

test.describe('needs-you board', () => {
  test('waits in its starting state, plays once when seen, announces, and replays on request', async ({ page }) => {
    await gotoReady(page, '/');
    // Below the fold: reset to the start, nothing outlined.
    await expect(row(page, 'deploy')).toHaveAttribute('data-state', 'working');
    await bring(page, 'needs-you');
    await expect(row(page, 'deploy')).toHaveAttribute('data-state', 'needs', { timeout: 10_000 });
    await expect.poll(() => deployWord(page), { timeout: 15_000 }).toBe('Needs input');
    await expect(page.getByRole('status')).toContainText('tests: Succeeded', { timeout: 15_000 });
    await expect(row(page, 'tests')).toHaveAttribute('data-state', 'done');
    const replay = page.getByRole('button', { name: 'Replay sample' });
    await expect(replay).toBeEnabled();

    // Scrolling away and back does not play again.
    await bring(page, 'compare');
    await bring(page, 'needs-you');
    await page.waitForTimeout(800);
    await expect(row(page, 'deploy')).toHaveAttribute('data-state', 'needs');
    expect(await deployWord(page)).toBe('Needs input');

    await replay.click();
    await expect(replay).toBeDisabled();
    await expect.poll(() => deployWord(page), { timeout: 15_000 }).toBe('Needs input');
    await expect(replay).toBeEnabled({ timeout: 15_000 });
    // The flaps are hidden from assistive technology and the words are real text.
    await expect(row(page, 'deploy').locator('[aria-hidden="true"] [data-fl]').first()).toBeAttached();
    await expect(row(page, 'deploy').locator('.sr-only')).toHaveText('Needs input');
  });

  test('reduced motion (OS setting): final state at once, no replay button, no waiting', async ({ browser }) => {
    const ctx = await browser.newContext({ reducedMotion: 'reduce', viewport: { width: 1440, height: 900 } });
    const page = await ctx.newPage();
    await gotoReady(page, '/');
    await bring(page, 'needs-you');
    await expect(row(page, 'deploy')).toHaveAttribute('data-state', 'needs');
    expect(await deployWord(page)).toBe('Needs input');
    await expect(page.getByRole('button', { name: 'Replay sample' })).toBeHidden();
    await expect(page.locator('#needs-you [data-row]')).toHaveCount(5);
    await ctx.close();
  });
});

test.describe('real app images', () => {
  test('are sized before they load: no layout shift while scrolling the whole page', async ({ page }) => {
    await page.addInitScript(() => {
      const w = window as unknown as { __cls: number };
      w.__cls = 0;
      new PerformanceObserver((list) => {
        for (const e of list.getEntries() as unknown as { value: number; hadRecentInput: boolean }[]) {
          if (!e.hadRecentInput) w.__cls += e.value;
        }
      }).observe({ type: 'layout-shift', buffered: true });
    });
    await gotoReady(page, '/');
    for (const id of ['compare', 'needs-you', 'real-app']) {
      await bring(page, id);
      await page.waitForTimeout(500);
    }
    await expect
      .poll(() => page.evaluate(() => [...document.images].every((i) => i.complete || i.loading === 'lazy')))
      .toBe(true);
    const cls = await page.evaluate(() => (window as unknown as { __cls: number }).__cls);
    expect(cls).toBeLessThan(0.02);
    const dims = await page.locator('#compare img, #real-app img').evaluateAll((imgs) =>
      (imgs as HTMLImageElement[]).map((i) => ({
        w: i.width,
        h: i.height,
        aw: i.getAttribute('width'),
        ah: i.getAttribute('height'),
        lazy: i.loading,
        nat: i.naturalWidth,
      })),
    );
    expect(dims.length).toBe(3);
    for (const d of dims) {
      expect(d.aw).toBe('1920');
      expect(d.ah).toBe('1080');
      expect(d.lazy).toBe('lazy');
      expect(Math.abs(d.h / d.w - 9 / 16)).toBeLessThan(0.01);
    }
  });

  test('the parallax moves the figures with a transform only (no layout change), and not with motion off', async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await gotoReady(page, '/');
    await page.locator('[data-hero-state="idle"]').waitFor({ state: 'attached', timeout: 20_000 });
    const fig = page.locator('#real-app figure').nth(1);
    const slot = page.locator('#real-app figure').nth(1).locator('xpath=..');
    await bring(page, 'real-app');
    await page.evaluate(() => window.scrollBy({ top: -150, behavior: 'instant' }));
    await expect.poll(() => fig.evaluate((e) => e.style.getPropertyValue('--py')), { timeout: 15_000 }).not.toBe('');
    const slotBefore = await slot.boundingBox();
    await page.evaluate(() => window.scrollBy({ top: -120, behavior: 'instant' }));
    await page.waitForTimeout(400);
    const slotAfter = await slot.boundingBox();
    expect(slotAfter!.y - slotBefore!.y).toBeGreaterThan(100); // the slot (layout) scrolled normally
    await page.getByRole('button', { name: 'Motion' }).click();
    expect(await fig.evaluate((e) => getComputedStyle(e).transform)).toBe('none');
  });
});

test.describe('home sections: CSP, idle frames, axe', () => {
  test('no CSP violations or console errors through all sections and interactions', async ({ page }) => {
    const watch = await watchViolations(page);
    await gotoReady(page, '/');
    for (const id of ['compare', 'needs-you', 'real-app']) await bring(page, id);
    await bring(page, 'compare');
    await page.getByRole('slider').focus();
    await page.keyboard.press('ArrowLeft');
    await page.getByRole('button', { name: 'Before', exact: true }).click();
    await bring(page, 'needs-you');
    await page.getByRole('button', { name: 'Replay sample' }).click({ timeout: 20_000 });
    await page.waitForTimeout(1500);
    await expect.poll(() => watch.violations()).toEqual([]);
    expect(watch.errors).toEqual([]);
  });

  test('zero animation frames at idle after the board has played', async ({ page }) => {
    await page.addInitScript(() => {
      const w = window as unknown as { __raf: number };
      w.__raf = 0;
      const raf = window.requestAnimationFrame.bind(window);
      window.requestAnimationFrame = (cb) =>
        raf((t) => {
          w.__raf++;
          cb(t);
        });
    });
    await gotoReady(page, '/');
    await page.locator('[data-hero-state="idle"]').waitFor({ state: 'attached', timeout: 20_000 });
    await bring(page, 'needs-you');
    await expect(page.getByRole('status')).toContainText('tests: Succeeded', { timeout: 20_000 });
    await page.waitForTimeout(1500);
    await page.evaluate(() => ((window as unknown as { __raf: number }).__raf = 0));
    await page.waitForTimeout(3000);
    expect(await page.evaluate(() => (window as unknown as { __raf: number }).__raf)).toBe(0);
    expect(await page.evaluate(() => document.getAnimations().length)).toBe(0);
  });

  for (const theme of ['dark', 'light'] as const) {
    for (const width of [390, 1440] as const) {
      test(`axe: ${theme} at ${width}px`, async ({ page }) => {
        await storePrefs(page, { theme });
        await page.setViewportSize({ width, height: 900 });
        await gotoReady(page, '/');
        await page.locator('[data-hero-state="idle"]').waitFor({ state: 'attached', timeout: 20_000 });
        await bring(page, 'needs-you');
        await expect(page.getByRole('status')).toContainText('tests: Succeeded', { timeout: 20_000 });
        const results = await new AxeBuilder({ page })
          .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
          .analyze();
        expect(results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(', ')}`)).toEqual(
          [],
        );
      });
    }
  }
});
