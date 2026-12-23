import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';
import { gotoReady as gotoReadyBase, storePrefs, watchViolations } from './helpers';

/** Navigate, wait for React, then for the hero's WebGL intro to finish so it does not compete for the CPU. */
async function gotoReady(page: Page, url: string) {
  const res = await gotoReadyBase(page, url);
  await page.locator('[data-hero-state="idle"]').waitFor({ state: 'attached', timeout: 30_000 });
  return res;
}

const panel = (page: Page, id: 'how' | 'actions') => page.locator(`#${id} [data-testid$="-panel"]`);
const pinEl = (page: Page, id: 'how' | 'actions') => page.locator(`#${id} [data-stage] > :first-child`);
/** Scrolls so that the section's sticky range is `p` (0 to 1) through, or its top is at the viewport top for p = 0. */
const through = (page: Page, id: string, p: number) =>
  page.evaluate(
    ([sid, frac]) => {
      const s = document.getElementById(sid)!.querySelector('[data-stage]') as HTMLElement;
      const top = s.getBoundingClientRect().top + window.scrollY;
      window.scrollTo({ top: top - 64 + (s.offsetHeight - (window.innerHeight - 64)) * (frac as number), behavior: 'instant' });
    },
    [id, p] as const,
  );
const sectionHeight = (page: Page, id: string) =>
  page.evaluate((sid) => (document.getElementById(sid)!.querySelector('[data-stage]') as HTMLElement).offsetHeight, id);

test.describe('closing sections without JavaScript', () => {
  test.use({ javaScriptEnabled: false });
  test('all the words, the diagrams and the links are in the HTML, and nothing is pinned', async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    for (const name of [
      'Close the window. Your work keeps going.',
      'Everything is an action. Script anything.',
      'Seyal is in preview.',
    ]) {
      await expect(page.getByRole('heading', { level: 2, name })).toBeVisible();
    }
    await expect(page.locator('#how ol li')).toHaveCount(3);
    await expect(page.locator('#how')).toContainText('Restart the service or the Mac');
    await expect(page.locator('#how')).toContainText('A diagram, not a live view');
    await expect(page.locator('#actions')).toContainText('seyalctl actions.list');
    await expect(page.locator('#actions')).toContainText('agent.explain');
    await expect(page.locator('#actions')).toContainText('A sample, not a live session');
    await expect(page.getByRole('link', { name: 'Watch releases on GitHub' })).toBeVisible();
    // No scroll length is reserved for animations that cannot run.
    expect(await sectionHeight(page, 'how')).toBeLessThan(900);
    expect(await sectionHeight(page, 'actions')).toBeLessThan(900);
    for (const id of ['how', 'actions', 'follow']) {
      await page.goto(`/#${id}`);
      await expect(page.locator(`#${id}`)).toBeInViewport({ ratio: 0.1 });
    }
  });
});

test.describe('anchors', () => {
  test('every section id is reachable and lands below the title bar', async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await gotoReady(page, '/');
    await page.getByRole('link', { name: 'See the difference' }).click();
    await expect(page).toHaveURL(/#compare$/);
    for (const id of ['compare', 'needs-you', 'handover', 'asks', 'how', 'doors', 'follow']) {
      await page.evaluate((h) => (location.hash = h), id);
      await expect(page.locator(`#${id}`)).toBeInViewport({ ratio: 0.1 });
      const top = await page.locator(`#${id} h2`).evaluate((h) => h.getBoundingClientRect().top);
      expect(top).toBeGreaterThanOrEqual(60);
    }
  });
});

test.describe('exploded view', () => {
  test('wide screen: pinned scroll length, the scene covers the diagram and follows the scroll', async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await gotoReady(page, '/');
    expect(await sectionHeight(page, 'how')).toBeGreaterThan(900 * 3);
    await through(page, 'how', 0);
    await expect(panel(page, 'how')).toHaveAttribute('data-view', 'scene', { timeout: 20_000 });
    const planes = page.locator('#how [data-testid="exploded-panel"] > div > div > div > div:nth-child(2) > div');
    await expect(planes).toHaveCount(5);
    const first = () => planes.first().evaluate((e) => (e as HTMLElement).style.transform);
    await expect.poll(first).toBe('translate3d(0px, 0px, 0px)');
    await expect(pinEl(page, 'how')).toHaveAttribute('data-step', '0');
    await through(page, 'how', 0.5);
    await expect(pinEl(page, 'how')).toHaveAttribute('data-step', '1', { timeout: 10_000 });
    await expect.poll(first, { timeout: 10_000 }).not.toBe('translate3d(0px, 0px, 0px)');
    await through(page, 'how', 1);
    await expect(pinEl(page, 'how')).toHaveAttribute('data-step', '2', { timeout: 10_000 });
    // The scene does not move the page: the sticky stage stays where it was.
    const top = await pinEl(page, 'how').evaluate((e) => e.getBoundingClientRect().top);
    expect(Math.abs(top - 64)).toBeLessThan(2);
    // The text stays real text and fully present while the scene plays.
    await expect(page.locator('#how ol li')).toHaveCount(3);
    await expect(page.locator('#how h3').first()).toBeVisible();
  });

  test('motion off: a static labelled diagram, no reserved scroll length, no scene', async ({ page }) => {
    await storePrefs(page, { motion: 'off' });
    await page.setViewportSize({ width: 1440, height: 900 });
    await gotoReady(page, '/');
    await page.locator('#how').scrollIntoViewIfNeeded();
    expect(await sectionHeight(page, 'how')).toBeLessThan(900);
    await page.waitForTimeout(800);
    await expect(panel(page, 'how')).toHaveAttribute('data-view', 'static');
    await expect(page.locator('#how [data-testid="exploded-panel"]')).toContainText('The background service');
    await expect(page.locator('#how [data-testid="exploded-panel"]')).toContainText('Your programs');
    await expect(page.locator('#how [data-testid="exploded-panel"]')).toContainText('Close the window: the top layer goes');
    expect(await page.locator('#how [data-testid="exploded-panel"] > div').count()).toBe(1);
  });

  test('reduced motion (OS): static, and the toggle brings the scene back without a reload', async ({ browser }) => {
    const ctx = await browser.newContext({ reducedMotion: 'reduce', viewport: { width: 1440, height: 900 } });
    const page = await ctx.newPage();
    await gotoReady(page, '/');
    expect(await sectionHeight(page, 'how')).toBeLessThan(900);
    await expect(panel(page, 'how')).toHaveAttribute('data-view', 'static');
    await page.getByRole('button', { name: 'Motion' }).click();
    await expect(page.locator('html')).toHaveAttribute('data-motion', 'on');
    await through(page, 'how', 0.2);
    await expect(panel(page, 'how')).toHaveAttribute('data-view', 'scene', { timeout: 20_000 });
    await ctx.close();
  });

  test('phone: not pinned, the words are all there, and the scene plays as the panel crosses the screen', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await gotoReady(page, '/');
    expect(await sectionHeight(page, 'how')).toBeLessThan(1400);
    await page.locator('#how').scrollIntoViewIfNeeded();
    await expect(panel(page, 'how')).toHaveAttribute('data-view', 'scene', { timeout: 20_000 });
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
    const link = page.getByRole('link', { name: 'What happens when you close, quit or restart Seyal' });
    expect((await link.boundingBox())!.height).toBeGreaterThanOrEqual(44);
  });
});

test.describe('action scene', () => {
  test('draws on a canvas over the diagram, lights cells under the pointer, and keeps the words', async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await gotoReady(page, '/');
    expect(await sectionHeight(page, 'actions')).toBeGreaterThan(900 * 2);
    await through(page, 'actions', 1);
    await expect(panel(page, 'actions')).toHaveAttribute('data-view', 'canvas', { timeout: 30_000 });
    const canvas = page.locator('#actions canvas');
    await expect(canvas).toHaveAttribute('aria-hidden', 'true');
    await page.waitForTimeout(600);
    const box = (await canvas.boundingBox())!;
    const shot = () => canvas.screenshot();
    const rest = await shot();
    await page.mouse.move(box.x + box.width * 0.5, box.y + box.height * 0.3, { steps: 4 });
    await expect.poll(async () => (await shot()).equals(rest), { timeout: 10_000 }).toBe(false);
    // The words stay in the page, whatever the canvas shows.
    await expect(page.locator('#actions')).toContainText('seyalctl actions.list');
    // Not blank: more than one colour in the capture.
    expect(rest.length).toBeGreaterThan(3000);
  });

  test('zero animation frames once the scroll has settled, and none while off screen', async ({ page }) => {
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
    await page.setViewportSize({ width: 1440, height: 900 });
    await gotoReady(page, '/');
    await through(page, 'actions', 0.6);
    await expect(panel(page, 'actions')).toHaveAttribute('data-view', 'canvas', { timeout: 30_000 });
    await through(page, 'how', 0.5);
    await through(page, 'actions', 0.7);
    await page.waitForTimeout(2500);
    await page.evaluate(() => ((window as unknown as { __raf: number }).__raf = 0));
    await page.waitForTimeout(3000);
    expect(await page.evaluate(() => (window as unknown as { __raf: number }).__raf)).toBe(0);
    // Far away from both scenes, scrolling to the top draws nothing for them either.
    await page.evaluate(() => window.scrollTo({ top: 0, behavior: 'instant' }));
    await page.waitForTimeout(1500);
    await page.evaluate(() => ((window as unknown as { __raf: number }).__raf = 0));
    await page.waitForTimeout(2000);
    expect(await page.evaluate(() => (window as unknown as { __raf: number }).__raf)).toBe(0);
  });

  test('a lost WebGL context hands back to the diagram without collapsing the stage', async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await gotoReady(page, '/');
    await through(page, 'actions', 0.5);
    await expect(panel(page, 'actions')).toHaveAttribute('data-view', 'canvas', { timeout: 30_000 });
    const before = await sectionHeight(page, 'actions');
    const y = await page.evaluate(() => scrollY);
    await page.evaluate(() => {
      const c = document.querySelector('#actions canvas') as HTMLCanvasElement;
      c.getContext('webgl2')!.getExtension('WEBGL_lose_context')!.loseContext();
    });
    await expect(panel(page, 'actions')).toHaveAttribute('data-view', 'static');
    await expect(page.locator('#actions [data-stage]')).not.toHaveAttribute('data-pin', 'off');
    expect(await sectionHeight(page, 'actions')).toBe(before);
    expect(Math.abs((await page.evaluate(() => scrollY)) - y)).toBeLessThan(2);
    await expect(page.locator('#actions')).toContainText('agent.explain');
  });

  test('a restored context starts a fresh canvas', async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await gotoReady(page, '/');
    await through(page, 'actions', 0.5);
    await expect(panel(page, 'actions')).toHaveAttribute('data-view', 'canvas', { timeout: 30_000 });
    await page.evaluate(() => {
      const w = window as unknown as { __ext: WEBGL_lose_context };
      const c = document.querySelector('#actions canvas') as HTMLCanvasElement;
      w.__ext = c.getContext('webgl2')!.getExtension('WEBGL_lose_context')!;
      w.__ext.loseContext();
    });
    await expect(panel(page, 'actions')).toHaveAttribute('data-view', 'static');
    await page.evaluate(() => (window as unknown as { __ext: WEBGL_lose_context }).__ext.restoreContext());
    await expect(panel(page, 'actions')).toHaveAttribute('data-view', 'canvas', { timeout: 20_000 });
    await expect(page.locator('#actions canvas')).toHaveCount(1);
  });

  test('without WebGL2 the diagram stays and nothing is pinned', async ({ page }) => {
    await page.addInitScript(() => {
      (window as unknown as { WebGL2RenderingContext?: unknown }).WebGL2RenderingContext = undefined;
      HTMLCanvasElement.prototype.getContext = (() => null) as never;
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await page.locator('html[data-ready]').waitFor({ state: 'attached' });
    await page.locator('#actions').scrollIntoViewIfNeeded();
    await expect(page.locator('#actions [data-stage]')).toHaveAttribute('data-pin', 'off');
    await expect(panel(page, 'actions')).toHaveAttribute('data-view', 'static');
    expect(await sectionHeight(page, 'actions')).toBeLessThan(900);
    await expect(page.locator('#actions')).toContainText('action registry');
  });

  test('motion off: the diagram only, and the page is quiet', async ({ page }) => {
    await storePrefs(page, { motion: 'off' });
    await page.setViewportSize({ width: 1440, height: 900 });
    await gotoReady(page, '/');
    await page.locator('#actions').scrollIntoViewIfNeeded();
    await page.waitForTimeout(800);
    await expect(panel(page, 'actions')).toHaveAttribute('data-view', 'static');
    expect(await sectionHeight(page, 'actions')).toBeLessThan(900);
    await expect(page.locator('#actions canvas')).toHaveCount(0);
  });

  test('phone: no pin, the panel is above the words and touch scrolls the page', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await gotoReady(page, '/');
    expect(await sectionHeight(page, 'actions')).toBeLessThan(1400);
    await page.locator('#actions').scrollIntoViewIfNeeded();
    await expect(panel(page, 'actions')).toHaveAttribute('data-view', 'canvas', { timeout: 30_000 });
    expect(await panel(page, 'actions').evaluate((e) => getComputedStyle(e).touchAction)).toBe('pan-y');
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  });
});

test.describe('motion toggle', () => {
  test('off and on twice: both scenes draw again and the page does not jump', async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await gotoReady(page, '/');
    const toggle = page.getByRole('button', { name: 'Motion' });
    // A real pointer click. locator.click() first calls scrollIntoViewIfNeeded, which scrolls the page by about half a
    // viewport because the button sits in the sticky title bar, and that would move the page the test is measuring.
    const motion = {
      click: async () => {
        const b = (await toggle.boundingBox())!;
        await page.mouse.click(b.x + b.width / 2, b.y + b.height / 2);
      },
    };
    const stageTop = (id: 'how' | 'actions') => pinEl(page, id).evaluate((e) => e.getBoundingClientRect().top);
    for (let round = 0; round < 2; round++) {
      for (const id of ['how', 'actions'] as const) {
        await through(page, id, 0.5);
        await expect(panel(page, id)).toHaveAttribute('data-view', id === 'how' ? 'scene' : 'canvas', { timeout: 30_000 });
        const before = await stageTop(id);
        await motion.click();
        await expect(page.locator('html')).toHaveAttribute('data-motion', 'off');
        expect(Math.abs((await stageTop(id)) - before), `${id} round ${round}, motion off`).toBeLessThan(2);
        await expect(panel(page, id)).toHaveAttribute('data-view', 'static');
        await motion.click();
        await expect(page.locator('html')).toHaveAttribute('data-motion', 'on');
        expect(Math.abs((await stageTop(id)) - before), `${id} round ${round}, motion on`).toBeLessThan(2);
        await expect(panel(page, id)).toHaveAttribute('data-view', id === 'how' ? 'scene' : 'canvas', { timeout: 30_000 });
      }
    }
  });
});

test.describe('closing section', () => {
  test('states the status and the two calls to action, no install command', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await gotoReady(page, '/');
    const f = page.locator('#follow');
    await f.scrollIntoViewIfNeeded();
    await expect(f).toContainText('There is no public release yet');
    for (const name of ['Watch releases on GitHub', 'Read the docs']) {
      const b = (await f.getByRole('link', { name }).boundingBox())!;
      expect(b.height).toBeGreaterThanOrEqual(44);
    }
    expect(await f.innerText()).not.toMatch(/brew|\.zip|\.dmg|curl/i);
  });
});

test.describe('closing sections: CSP, layout shift, axe', () => {
  test('no CSP violations or console errors through the new sections, and no layout shift', async ({ page }) => {
    await page.addInitScript(() => {
      const w = window as unknown as { __cls: number };
      w.__cls = 0;
      new PerformanceObserver((list) => {
        for (const e of list.getEntries() as unknown as { value: number; hadRecentInput: boolean }[]) {
          if (!e.hadRecentInput) w.__cls += e.value;
        }
      }).observe({ type: 'layout-shift', buffered: true });
    });
    const watch = await watchViolations(page);
    await page.setViewportSize({ width: 1440, height: 900 });
    await gotoReady(page, '/');
    for (const p of [0, 0.3, 0.6, 1]) await through(page, 'how', p);
    for (const p of [0, 0.5, 1]) await through(page, 'actions', p);
    await page.locator('#follow').scrollIntoViewIfNeeded();
    await page.waitForTimeout(800);
    await expect.poll(() => watch.violations()).toEqual([]);
    expect(watch.errors).toEqual([]);
    expect(await page.evaluate(() => (window as unknown as { __cls: number }).__cls)).toBeLessThan(0.02);
  });

  for (const theme of ['dark', 'light'] as const) {
    for (const width of [390, 1440] as const) {
      test(`axe: ${theme} at ${width}px, with both scenes live`, async ({ page }) => {
        await storePrefs(page, { theme });
        await page.setViewportSize({ width, height: 900 });
        await gotoReady(page, '/');
        for (const id of ['how', 'actions'] as const) {
          if (width > 899) await through(page, id, 0.5);
          else await page.locator(`#${id}`).scrollIntoViewIfNeeded();
          await expect(panel(page, id)).toHaveAttribute('data-view', id === 'how' ? 'scene' : 'canvas', { timeout: 30_000 });
          await page.waitForTimeout(600);
          const results = await new AxeBuilder({ page })
            .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
            .analyze();
          expect(
            results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(', ')}`),
            id,
          ).toEqual([]);
        }
      });
    }
  }
});
