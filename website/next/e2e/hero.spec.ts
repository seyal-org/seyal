import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';
import { gotoReady, storePrefs, watchViolations } from './helpers';

const live = (page: Page) => page.locator('[data-layer="canvas"]');
const idle = (page: Page) => page.locator('[data-hero-state="idle"]');

/** Counts animation-frame callbacks and WebGL draw calls from the first byte of the page. */
async function countFrames(page: Page) {
  await page.addInitScript(() => {
    const w = window as unknown as { __raf: number; __draws: number };
    w.__raf = 0;
    w.__draws = 0;
    const raf = window.requestAnimationFrame.bind(window);
    window.requestAnimationFrame = (cb) =>
      raf((t) => {
        w.__raf++;
        cb(t);
      });
    const draw = WebGL2RenderingContext.prototype.drawArrays;
    WebGL2RenderingContext.prototype.drawArrays = function (...a: Parameters<typeof draw>) {
      w.__draws++;
      return draw.apply(this, a);
    };
  });
  return {
    read: () => page.evaluate(() => ({ raf: (window as unknown as { __raf: number }).__raf, draws: (window as unknown as { __draws: number }).__draws })),
    reset: () => page.evaluate(() => { (window as unknown as { __raf: number }).__raf = 0; (window as unknown as { __draws: number }).__draws = 0; }),
  };
}

/** Number of distinct colours and the share of non-panel pixels in a PNG, decoded in the page. */
async function inkOf(page: Page, png: Buffer) {
  return page.evaluate(async (b64) => {
    const img = new Image();
    img.src = `data:image/png;base64,${b64}`;
    await img.decode();
    const c = document.createElement('canvas');
    c.width = img.width;
    c.height = img.height;
    const g = c.getContext('2d', { willReadFrequently: true });
    if (!g) throw new Error('no 2d');
    g.drawImage(img, 0, 0);
    const d = g.getImageData(0, 0, c.width, c.height).data;
    const colours = new Set<number>();
    let lit = 0;
    for (let i = 0; i < d.length; i += 4) {
      colours.add(((d[i] ?? 0) << 16) | ((d[i + 1] ?? 0) << 8) | (d[i + 2] ?? 0));
      if ((d[i + 2] ?? 0) > 120) lit++;
    }
    return { colours: colours.size, lit: lit / (d.length / 4) };
  }, png.toString('base64'));
}

test.describe('hero without JavaScript', () => {
  test.use({ javaScriptEnabled: false });
  test('shows the heading, copy, names and the CSS word', async ({ page }) => {
    await page.goto('/');
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('The terminal that keeps your work running.');
    await expect(page.getByText('Seyal is a native terminal for everyday command-line work.')).toBeVisible();
    await expect(page.getByText('Preview. macOS Apple Silicon. No public release yet.')).toBeVisible();
    await expect(page.getByText('Seyal is Tamil for action')).toBeVisible();
    await page.getByText('Seyal in 64 scripts').click();
    await expect(page.locator('details li')).toHaveCount(64);
    await expect(page.locator('li [lang="ta"]')).toHaveText('செயல்');
    const word = await page.locator('[data-word]').evaluate((e) => getComputedStyle(e, '::after').content);
    expect(word).toBe('"Seyal"');
    await expect(page.locator('[data-layer]')).toHaveAttribute('data-layer', 'static');
  });
});

test.describe('hero canvas', () => {
  test('draws a non-blank word and swaps out the static layer', async ({ page }) => {
    const watch = await watchViolations(page);
    await gotoReady(page, '/');
    await expect(live(page)).toBeAttached({ timeout: 15_000 });
    await expect(idle(page)).toBeAttached({ timeout: 15_000 });
    const png = await page.locator('canvas[aria-hidden="true"]').screenshot();
    const ink = await inkOf(page, png);
    expect(ink.colours).toBeGreaterThan(40);
    expect(ink.lit).toBeGreaterThan(0.1);
    await expect(page.locator('[data-word]')).toBeHidden();
    await expect(page.locator('canvas')).toHaveAttribute('aria-hidden', 'true');
    expect(await watch.violations()).toEqual([]);
  });

  test('the canvas is not loaded before first paint: the h1 is the largest contentful paint', async ({ page }) => {
    await gotoReady(page, '/');
    await expect(idle(page)).toBeAttached({ timeout: 15_000 });
    const lcp = await page.evaluate(
      () =>
        new Promise<{ tag: string; text: string }>((resolve) => {
          new PerformanceObserver((list) => {
            const e = list.getEntries().at(-1) as (PerformanceEntry & { element?: Element }) | undefined;
            if (e?.element) resolve({ tag: e.element.tagName, text: e.element.textContent?.slice(0, 40) ?? '' });
          }).observe({ type: 'largest-contentful-paint', buffered: true });
        }),
    );
    expect(lcp.tag).toBe('H1');
  });

  test('draws nothing and schedules no frames while idle', async ({ page }) => {
    const frames = await countFrames(page);
    await gotoReady(page, '/');
    await expect(idle(page)).toBeAttached({ timeout: 15_000 });
    await page.waitForTimeout(300);
    const before = await frames.read();
    expect(before.draws).toBeGreaterThan(0);
    await frames.reset();
    await page.waitForTimeout(3000);
    expect(await frames.read()).toEqual({ raf: 0, draws: 0 });
  });

  test('pointer shimmer draws only while the pointer moves, shows a tooltip, then goes idle again', async ({ page }) => {
    const frames = await countFrames(page);
    await gotoReady(page, '/');
    await expect(idle(page)).toBeAttached({ timeout: 15_000 });
    const box = (await page.locator('canvas').boundingBox())!;
    const tip = page.locator('[aria-hidden="true"][data-show]');
    await frames.reset();
    let found = false;
    for (let x = box.x + box.width * 0.12; x < box.x + box.width * 0.9 && !found; x += 17) {
      await page.mouse.move(x, box.y + box.height * 0.5);
      found = await tip.count().then((n) => n > 0);
    }
    expect(found).toBe(true);
    await expect(tip).toContainText('name transliteration');
    expect((await frames.read()).draws).toBeGreaterThan(0);
    await page.mouse.move(box.x + 5, 5); // leaves the terminal
    await expect(tip).toHaveCount(0);
    await page.waitForTimeout(500);
    await frames.reset();
    await page.waitForTimeout(1500);
    expect(await frames.read()).toEqual({ raf: 0, draws: 0 });
  });

  test('context loss falls back to the static word without errors', async ({ page }) => {
    const watch = await watchViolations(page);
    await gotoReady(page, '/');
    await expect(live(page)).toBeAttached({ timeout: 15_000 });
    await page.evaluate(() => {
      const gl = document.querySelector('canvas')?.getContext('webgl2');
      gl?.getExtension('WEBGL_lose_context')?.loseContext();
    });
    await expect(page.locator('[data-layer="static"]')).toBeAttached();
    await expect(page.locator('[data-word]')).toBeVisible();
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
    expect(watch.errors).toEqual([]);
    expect(await watch.violations()).toEqual([]);
  });

  test('stays on the static word when WebGL2 is missing', async ({ page }) => {
    await page.addInitScript(() => {
      HTMLCanvasElement.prototype.getContext = ((orig) =>
        function (this: HTMLCanvasElement, type: string, ...rest: unknown[]) {
          return type === 'webgl2' ? null : (orig as (...a: unknown[]) => unknown).call(this, type, ...rest);
        })(HTMLCanvasElement.prototype.getContext) as typeof HTMLCanvasElement.prototype.getContext;
    });
    const watch = await watchViolations(page);
    await gotoReady(page, '/');
    await page.waitForTimeout(2500);
    await expect(page.locator('[data-layer="static"]')).toBeAttached();
    await expect(page.locator('[data-word]')).toBeVisible();
    expect(watch.errors).toEqual([]);
  });

  test('motion off draws one still final frame and ignores the pointer', async ({ page }) => {
    const frames = await countFrames(page);
    await storePrefs(page, { motion: 'off' });
    await gotoReady(page, '/');
    await expect(live(page)).toBeAttached({ timeout: 15_000 });
    await expect(idle(page)).toBeAttached();
    await page.waitForTimeout(300);
    await frames.reset();
    const box = (await page.locator('canvas').boundingBox())!;
    for (let x = box.x + 40; x < box.x + box.width - 40; x += 60) await page.mouse.move(x, box.y + box.height * 0.5);
    await page.waitForTimeout(500);
    expect(await frames.read()).toEqual({ raf: 0, draws: 0 });
    await expect(page.locator('[data-show]')).toHaveCount(0);
    const ink = await inkOf(page, await page.locator('canvas').screenshot());
    expect(ink.lit).toBeGreaterThan(0.1); // the final frame, not the empty first frame of the intro
  });

  test('toggling motion on at runtime does not reload and keeps the page working', async ({ page }) => {
    await storePrefs(page, { motion: 'off' });
    await gotoReady(page, '/');
    await expect(live(page)).toBeAttached({ timeout: 15_000 });
    await page.getByRole('button', { name: 'Motion' }).click();
    await expect(page.locator('html')).toHaveAttribute('data-motion', 'on');
    const box = (await page.locator('canvas').boundingBox())!;
    let found = false;
    for (let x = box.x + box.width * 0.12; x < box.x + box.width * 0.9 && !found; x += 17) {
      await page.mouse.move(x, box.y + box.height * 0.5);
      found = (await page.locator('[data-show]').count()) > 0;
    }
    expect(found).toBe(true);
  });

  test('keyboard: the canvas takes no focus and Tab reaches the buttons', async ({ page }) => {
    await gotoReady(page, '/');
    await expect(live(page)).toBeAttached({ timeout: 15_000 });
    expect(await page.locator('canvas').evaluate((c) => c.tabIndex)).toBe(-1);
    await page.getByRole('link', { name: 'See the difference' }).focus();
    await page.keyboard.press('Tab');
    await expect(page.getByRole('link', { name: 'Read the docs' })).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(page.getByRole('link', { name: 'Read the docs' })).not.toBeFocused();
  });

  test('resizing keeps the canvas filled and idle afterwards', async ({ page }) => {
    const frames = await countFrames(page);
    await page.setViewportSize({ width: 1200, height: 800 });
    await gotoReady(page, '/');
    await expect(idle(page)).toBeAttached({ timeout: 15_000 });
    await page.setViewportSize({ width: 700, height: 900 });
    await expect.poll(async () => (await frames.read()).draws, { timeout: 5000 }).toBeGreaterThan(1);
    await page.waitForTimeout(600);
    const ink = await inkOf(page, await page.locator('canvas').screenshot());
    expect(ink.lit).toBeGreaterThan(0.1);
    await frames.reset();
    await page.waitForTimeout(1500);
    expect(await frames.read()).toEqual({ raf: 0, draws: 0 });
  });
});

test.describe('hero accessibility with the canvas live', () => {
  for (const theme of ['dark', 'light'] as const) {
    for (const width of [390, 1440] as const) {
      test(`axe: ${theme} at ${width}px`, async ({ page }) => {
        await storePrefs(page, { theme });
        await page.setViewportSize({ width, height: 900 });
        await gotoReady(page, '/');
        await expect(idle(page)).toBeAttached({ timeout: 15_000 });
        const results = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa']).analyze();
        expect(results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(', ')}`)).toEqual([]);
      });
    }
  }
});
