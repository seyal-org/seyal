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
const agentWord = (page: Page, id = 'refactor') =>
  row(page, id).evaluate((r) =>
    [...r.querySelectorAll('[data-fl] .t b')]
      .map((b) => b.textContent || ' ')
      .join('')
      .trim(),
  );
test.describe('home sections without JavaScript', () => {
  test.use({ javaScriptEnabled: false });
  test('all copy, both compare panes side by side, board words, captions and sized images are in the HTML', async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await expect(page.getByRole('heading', { level: 2, name: 'Same work. Different terminal.' })).toBeVisible();
    await expect(page.getByRole('heading', { level: 2, name: 'Know which one needs you.' })).toBeVisible();
    await expect(page.getByRole('heading', { level: 2, name: 'The real app.' })).toBeVisible();
    // Both panes are there at once, side by side, and the controls that need JS are not offered.
    const before = (await page.getByRole('group', { name: /Before: a plain single-pane terminal/ }).boundingBox())!;
    const after = (await page.getByRole('img', { name: /Seyal on macOS/ }).boundingBox())!;
    expect(before.x + before.width).toBeLessThanOrEqual(after.x + 1);
    expect(before.width).toBeGreaterThan(400);
    expect(after.width).toBeGreaterThan(400);
    await expect(page.getByRole('slider')).toBeHidden();
    await expect(page.getByRole('radio', { name: 'Before' })).toBeHidden();
    await expect(page.getByRole('button', { name: /Play sample/ })).toBeHidden();
    // The board: a status only on agents, as text, in its final state.
    await expect(row(page, 'refactor').locator('.sr-only')).toHaveText('Needs input');
    await expect(row(page, 'docs').locator('.sr-only')).toHaveText('Succeeded');
    await expect(row(page, 'build')).toContainText('Running');
    await expect(row(page, 'refactor')).toContainText('status observed');
    expect(await agentWord(page)).toBe('Needs input');
    await expect(row(page, 'refactor')).toHaveAttribute('data-state', 'needs');
    const captions = await page.locator('#real-app figcaption').allTextContents();
    expect(captions).toHaveLength(2);
    for (const c of captions) {
      expect(c).toMatch(
        /Synthetic sample from a development build, rendered offscreen by the scene runner\. Added to the repository in [0-9a-f]{9}\./,
      );
    }
    await page.getByRole('link', { name: 'See the difference' }).click();
    await expect(page).toHaveURL(/#compare$/);
  });
});

test.describe('compare slider', () => {
  test('a native range: keyboard, drag and the Before/After radios move one divider', async ({ page }) => {
    await gotoReady(page, '/');
    await bring(page, 'compare');
    const slider = page.getByRole('slider');
    expect(await slider.evaluate((e) => e.tagName + (e as HTMLInputElement).type)).toBe('INPUTrange');
    await expect(slider).toHaveValue('500');
    await slider.focus();
    await expect(slider).toBeFocused();
    await page.keyboard.press('ArrowRight');
    await expect(slider).toHaveValue('550');
    await page.keyboard.press('PageDown');
    await expect(slider).toHaveValue('350');
    await page.keyboard.press('End');
    await expect(slider).toHaveValue('1000');
    await expect(slider).toHaveAttribute('aria-valuetext', 'Before: a plain terminal');
    await expect(page.getByRole('radio', { name: 'Before' })).toBeChecked();
    await page.keyboard.press('Home');
    await expect(slider).toHaveValue('0');
    await expect(page.getByRole('radio', { name: 'After' })).toBeChecked();
    // A visible focus ring, at least 2 px, on the control itself.
    const ring = await slider.evaluate((e) => ({
      s: getComputedStyle(e).outlineStyle,
      w: parseFloat(getComputedStyle(e).outlineWidth),
    }));
    expect(ring.s).toBe('solid');
    expect(ring.w).toBeGreaterThanOrEqual(2);

    // Drag with the mouse from anywhere on the picture.
    const box = (await page.locator('[data-compare]').boundingBox())!;
    await page.mouse.move(box.x + box.width * 0.5, box.y + box.height * 0.2);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width * 0.8, box.y + box.height * 0.4, { steps: 6 });
    await page.mouse.up();
    const v = Number(await slider.inputValue());
    expect(v).toBeGreaterThan(740);
    expect(v).toBeLessThan(860);
    await expect(page.getByRole('radio', { name: 'Before' })).not.toBeChecked();
    await expect(page.getByRole('radio', { name: 'After' })).not.toBeChecked();

    // The radios animate to each end (about 0.9 s).
    // The component marks the travel (data-travel) while the divider moves, so the test waits for that signal, not for
    // 0.9 s of wall clock a loaded machine may stretch.
    const arrived = () => expect(page.locator('[data-compare]:not([data-travel])')).toHaveCount(1, { timeout: 30_000 });
    await page.getByRole('radio', { name: 'Before' }).check();
    await arrived();
    await expect(slider).toHaveValue('1000');
    await expect(page.getByRole('radio', { name: 'Before' })).toBeChecked();
    await page.getByRole('radio', { name: 'After' }).check();
    await arrived();
    await expect(slider).toHaveValue('0');
  });

  test('keeps touch scrolling (touch-action pan-y) and targets of at least 44 px', async ({ page }) => {
    await gotoReady(page, '/');
    expect(await page.locator('[data-compare]').evaluate((e) => getComputedStyle(e).touchAction)).toBe('pan-y');
    expect(await page.getByRole('slider').evaluate((e) => getComputedStyle(e).touchAction)).toBe('pan-y');
    for (const name of ['Before', 'After']) {
      const b = (await page.getByRole('radio', { name }).boundingBox())!;
      expect(b.height, name).toBeGreaterThanOrEqual(44);
    }
  });

  test('the plain terminal text is at least 12 px at 390 px', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await gotoReady(page, '/');
    const px = await page.locator('#compare pre').evaluate((e) => parseFloat(getComputedStyle(e).fontSize));
    expect(px).toBeGreaterThanOrEqual(12);
    // Decoration lines are hidden at this width, so the text still fits the picture.
    const fits = await page
      .locator('#compare pre')
      .evaluate((e) => e.getBoundingClientRect().bottom <= e.closest('[data-compare]')!.getBoundingClientRect().bottom);
    expect(fits).toBe(true);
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
  test('wide screen: waits in its starting state, plays once when seen, announces, and replays on request', async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1440, height: 600 }); // a short screen: the board must still be reachable
    await gotoReady(page, '/');
    // Below the fold: reset to the start, nothing marked.
    await expect(row(page, 'refactor')).toHaveAttribute('data-state', 'working');
    await expect(page.getByRole('button', { name: 'Play sample' })).toBeVisible();
    await bring(page, 'needs-you');
    await expect(row(page, 'refactor')).toHaveAttribute('data-state', 'needs', { timeout: 10_000 });
    await expect.poll(() => agentWord(page), { timeout: 15_000 }).toBe('Needs input');
    await expect(page.getByRole('status')).toContainText('refactor: Needs input, observed', { timeout: 15_000 });
    await expect(page.getByRole('status')).toContainText('docs: Succeeded, claimed');
    await expect(row(page, 'docs')).toHaveAttribute('data-state', 'done');
    const replay = page.getByRole('button', { name: 'Replay sample' });
    await expect(replay).toHaveAttribute('aria-disabled', 'false');

    // Scrolling away and back does not play again.
    await bring(page, 'compare');
    await bring(page, 'needs-you');
    await page.waitForTimeout(800);
    await expect(row(page, 'refactor')).toHaveAttribute('data-state', 'needs');
    expect(await agentWord(page)).toBe('Needs input');

    // The button keeps focus while a play runs, and a second press is ignored.
    await replay.focus();
    await replay.click();
    await expect(replay).toHaveAttribute('aria-disabled', 'true');
    await expect(replay).toBeFocused();
    await replay.click();
    await expect.poll(() => agentWord(page), { timeout: 15_000 }).toBe('Needs input');
    await expect(replay).toHaveAttribute('aria-disabled', 'false', { timeout: 15_000 });
    await expect(replay).toBeFocused();
    await expect(row(page, 'refactor').locator('[aria-hidden="true"] [data-fl]').first()).toBeAttached();
    await expect(row(page, 'refactor').locator('.sr-only')).toHaveText('Needs input');
  });

  test('narrow screen: no autoplay, the final state shows, and Play runs it', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 700 });
    await gotoReady(page, '/');
    await bring(page, 'needs-you');
    await page.waitForTimeout(1500);
    await expect(row(page, 'refactor')).toHaveAttribute('data-state', 'needs');
    expect(await agentWord(page)).toBe('Needs input');
    await expect(page.getByRole('status')).toHaveText('');
    const play = page.getByRole('button', { name: 'Play sample' });
    const hb = (await play.boundingBox())!;
    expect(hb.height).toBeGreaterThanOrEqual(44);
    await play.click();
    await expect(row(page, 'refactor'))
      .toHaveAttribute('data-state', 'working', { timeout: 2000 })
      .catch(() => undefined);
    await expect(page.getByRole('status')).toContainText('docs: Succeeded, claimed', { timeout: 20_000 });
    expect(await agentWord(page)).toBe('Needs input');
    await expect(page.getByRole('button', { name: 'Replay sample' })).toBeVisible();
  });

  test('reduced motion (OS setting): final state at once, no play button, no waiting', async ({ browser }) => {
    const ctx = await browser.newContext({ reducedMotion: 'reduce', viewport: { width: 1440, height: 900 } });
    const page = await ctx.newPage();
    await gotoReady(page, '/');
    await bring(page, 'needs-you');
    await expect(row(page, 'refactor')).toHaveAttribute('data-state', 'needs');
    expect(await agentWord(page)).toBe('Needs input');
    await expect(page.getByRole('button', { name: /Play sample|Replay sample/ })).toBeHidden();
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
    await page.getByRole('radio', { name: 'Before' }).check();
    await bring(page, 'needs-you');
    await page.getByRole('button', { name: /Play sample|Replay sample/ }).click({ timeout: 20_000 });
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
    await expect(page.getByRole('status')).toContainText('docs: Succeeded, claimed', { timeout: 20_000 });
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
        // Wide screens autoplay: wait for the last flap. Narrow ones show the final state at once.
        if (width > 820)
          await expect(page.getByRole('status')).toContainText('docs: Succeeded, claimed', { timeout: 20_000 });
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
