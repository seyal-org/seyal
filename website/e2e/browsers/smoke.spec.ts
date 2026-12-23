import { expect, test } from '@playwright/test';
import { gotoReady, watchViolations } from '../helpers';

// Smoke subset for WebKit and Firefox (npm run e2e:browsers). The behaviour is covered in depth in Chromium by the
// default suite; here the question is only whether each engine renders and drives the same page.
// The palette opens with Control+Shift+P in every engine: the code accepts Control or Meta (see shell.spec.ts).

test('home renders its headline, the hero shows the canvas or its static word, and nothing errors', async ({ page }) => {
  const watch = await watchViolations(page);
  await gotoReady(page, '/');
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('The terminal that keeps your work running.');
  // WebGL2 may be missing or software-only in headless engines: both layers are valid, a blank hero is not.
  await expect(page.locator('[data-layer]')).toHaveAttribute('data-layer', /^(static|canvas)$/);
  await expect(page.getByText('Describes build:')).toBeVisible();
  await expect.poll(() => watch.violations()).toEqual([]);
  expect(watch.errors).toEqual([]);
});

test('compare slider moves with the keyboard', async ({ page }) => {
  await gotoReady(page, '/');
  const slider = page.getByRole('slider');
  await slider.scrollIntoViewIfNeeded();
  await slider.focus();
  await expect(slider).toHaveValue('500');
  await page.keyboard.press('ArrowRight');
  await expect(slider).toHaveValue('550');
  await page.keyboard.press('End');
  await expect(slider).toHaveValue('1000');
});

test('needs-you board plays when asked', async ({ page }) => {
  await gotoReady(page, '/');
  const play = page.getByRole('button', { name: /Play sample|Replay sample/ });
  await play.scrollIntoViewIfNeeded();
  await expect(page.locator('[data-row="refactor"]')).toBeVisible();
  await expect(page.locator('[data-row="refactor"]')).toHaveAttribute('data-state', 'needs', { timeout: 30_000 });
  await expect(page.getByRole('status')).toContainText('refactor: Needs input, observed', { timeout: 30_000 });
});

test('docs page renders with sidebar, headings and a working search palette', async ({ page }) => {
  await gotoReady(page, '/docs/start/quick-start/');
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
  await expect(page.getByRole('navigation', { name: /docs|sidebar/i }).first()).toBeVisible();
  await page.keyboard.press('Control+Shift+P');
  const combo = page.getByRole('combobox');
  await expect(combo).toBeFocused();
  await combo.fill('changelog');
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/\/changelog\/$/);
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
});

test('theme and motion toggles apply and persist', async ({ page }) => {
  await gotoReady(page, '/');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
  await page.getByRole('button', { name: 'Light theme' }).click();
  await page.getByRole('button', { name: 'Motion' }).click();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
  await expect(page.locator('html')).toHaveAttribute('data-motion', 'off');
  await page.reload();
  await page.locator('html[data-ready]').waitFor({ state: 'attached' });
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
  // The page background comes from tokens on the root element: an engine that drops the token must not leave it transparent.
  expect(await page.evaluate(() => getComputedStyle(document.documentElement).backgroundColor)).toBe('rgb(241, 241, 244)');
});

test.describe('without JavaScript', () => {
  test.use({ javaScriptEnabled: false });
  test('home and a docs page keep their content', async ({ page }) => {
    await page.goto('/');
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('The terminal that keeps your work running.');
    await expect(page.getByRole('heading', { level: 2, name: 'Same work. Different terminal.' })).toBeVisible();
    await page.goto('/docs/start/quick-start/');
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
  });
});

test('no horizontal overflow at 390px and 1440px', async ({ page }) => {
  for (const width of [390, 1440]) {
    await page.setViewportSize({ width, height: 900 });
    for (const route of ['/', '/features/', '/docs/start/quick-start/']) {
      await gotoReady(page, route);
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), `${route} at ${width}`).toBe(true);
    }
  }
});
