import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';
import { heroProfile } from '../src/components/scenes/cellfield/decide';
import { gotoReady, storePrefs, watchViolations } from './helpers';

const SANS_STACK = 'ui-sans-serif,-apple-system,BlinkMacSystemFont,"SF Pro Text",system-ui,sans-serif';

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
    await expect(page.getByText('Preview. macOS Apple Silicon. No public release yet: this page describes the development build.')).toBeVisible();
    await expect(page.getByText('Seyal is Tamil for action')).toBeVisible();
    await page.getByText('Seyal in 64 languages').click();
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
    const png = await page.getByTestId('hero-canvas').screenshot();
    const ink = await inkOf(page, png);
    expect(ink.colours).toBeGreaterThan(40);
    expect(ink.lit).toBeGreaterThan(0.1);
    await expect(page.locator('[data-word]')).toBeHidden();
    await expect(page.getByTestId('hero-canvas')).toHaveAttribute('aria-hidden', 'true');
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

  test('draws nothing and schedules no frames while idle (5 s)', async ({ page }) => {
    const frames = await countFrames(page);
    await gotoReady(page, '/');
    await expect(idle(page)).toBeAttached({ timeout: 15_000 });
    await page.waitForTimeout(300);
    const before = await frames.read();
    expect(before.draws).toBeGreaterThan(0);
    await frames.reset();
    await page.waitForTimeout(5000);
    expect(await frames.read()).toEqual({ raf: 0, draws: 0 });
  });

  test('pointer shimmer draws only while the pointer moves, shows a tooltip, then goes idle again', async ({ page }) => {
    const frames = await countFrames(page);
    await gotoReady(page, '/');
    await expect(idle(page)).toBeAttached({ timeout: 15_000 });
    const box = (await page.getByTestId('hero-canvas').boundingBox())!;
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

  test('a failed start leaks nothing: static word, lost GL context, no stray listeners or errors', async ({ page }) => {
    await page.addInitScript(() => {
      // The 2d canvas fails after the GL context, observers and listeners exist: the late-failure path.
      const orig = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function (this: HTMLCanvasElement, type: string, ...rest: unknown[]) {
        if (type === '2d') return null;
        return (orig as (...a: unknown[]) => unknown).call(this, type, ...rest);
      } as typeof HTMLCanvasElement.prototype.getContext;
    });
    const watch = await watchViolations(page);
    await gotoReady(page, '/');
    await expect(page.locator('[data-layer="static"]')).toBeAttached();
    await page.waitForTimeout(2500);
    await expect(page.locator('[data-word]')).toBeVisible();
    expect(await page.getByTestId('hero-canvas').evaluate((c) => ((c as HTMLCanvasElement).getContext('webgl2') as WebGL2RenderingContext).isContextLost())).toBe(true);
    // the pointer listeners are gone: moving over the window never shows a tooltip
    const box = (await page.locator('[data-layer]').boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.move(box.x + box.width / 2 + 40, box.y + box.height / 2);
    await expect(page.locator('[data-show]')).toHaveCount(0);
    expect(watch.errors).toEqual([]);
  });

  test('an atlas larger than the GPU texture limit falls back to the static word', async ({ page }) => {
    await page.addInitScript(() => {
      const orig = WebGL2RenderingContext.prototype.getParameter;
      WebGL2RenderingContext.prototype.getParameter = function (this: WebGL2RenderingContext, p: number) {
        return p === this.MAX_TEXTURE_SIZE ? 64 : orig.call(this, p);
      };
    });
    const watch = await watchViolations(page);
    await gotoReady(page, '/');
    await page.waitForTimeout(2500);
    await expect(page.locator('[data-layer="static"]')).toBeAttached();
    await expect(page.locator('[data-word]')).toBeVisible();
    expect(watch.errors).toEqual([]);
  });

  test('a lost context is not restored: the static word stays after restoreContext', async ({ page }) => {
    await gotoReady(page, '/');
    await expect(live(page)).toBeAttached({ timeout: 15_000 });
    await page.evaluate(() => {
      const ext = document.querySelector('canvas')?.getContext('webgl2')?.getExtension('WEBGL_lose_context');
      ext?.loseContext();
      setTimeout(() => ext?.restoreContext(), 100);
    });
    await expect(page.locator('[data-layer="static"]')).toBeAttached();
    await page.waitForTimeout(800);
    await expect(page.locator('[data-layer="static"]')).toBeAttached();
    await expect(page.locator('[data-word]')).toBeVisible();
  });

  test('the tooltip goes away when the page scrolls', async ({ page }) => {
    await gotoReady(page, '/');
    await expect(idle(page)).toBeAttached({ timeout: 15_000 });
    const box = (await page.getByTestId('hero-canvas').boundingBox())!;
    let found = false;
    for (let x = box.x + box.width * 0.12; x < box.x + box.width * 0.9 && !found; x += 17) {
      await page.mouse.move(x, box.y + box.height * 0.5);
      found = (await page.locator('[data-show]').count()) > 0;
    }
    expect(found).toBe(true);
    await page.evaluate(() => window.scrollBy(0, 40));
    await expect(page.locator('[data-show]')).toHaveCount(0);
  });

  test('a change of pixel ratio rebuilds the canvas at the new density', async ({ page }) => {
    // Headless Chromium does not fire resolution media-query events when the ratio is emulated, so the page's
    // listener is captured and fired by hand after the emulated change.
    await page.addInitScript(() => {
      const w = window as unknown as { __dprListeners: (() => void)[]; __fireDpr: () => void };
      w.__dprListeners = [];
      w.__fireDpr = () => w.__dprListeners.forEach((l) => l());
      const mm = window.matchMedia.bind(window);
      window.matchMedia = (q: string) => {
        const m = mm(q);
        if (q.startsWith('(resolution:')) {
          const add = m.addEventListener.bind(m) as (t: string, l: EventListenerOrEventListenerObject) => void;
          m.addEventListener = ((t: string, l: EventListenerOrEventListenerObject) => {
            if (t === 'change') w.__dprListeners.push(() => (typeof l === 'function' ? l(new Event('change')) : l.handleEvent(new Event('change'))));
            else add(t, l);
          }) as typeof m.addEventListener;
        }
        return m;
      };
    });
    await page.setViewportSize({ width: 1200, height: 800 });
    await gotoReady(page, '/');
    await expect(idle(page)).toBeAttached({ timeout: 15_000 });
    const css = await page.getByTestId('hero-canvas').evaluate((c) => c.clientWidth);
    const before = await page.getByTestId('hero-canvas').evaluate((c) => (c as HTMLCanvasElement).width);
    expect(before).toBe(css);
    const cdp = await page.context().newCDPSession(page);
    await cdp.send('Emulation.setDeviceMetricsOverride', { width: 1200, height: 800, deviceScaleFactor: 2, mobile: false });
    await expect.poll(() => page.evaluate(() => window.devicePixelRatio)).toBe(2);
    await page.evaluate(() => (window as unknown as { __fireDpr: () => void }).__fireDpr());
    await expect.poll(() => page.getByTestId('hero-canvas').evaluate((c) => (c as HTMLCanvasElement).width), { timeout: 15_000 }).toBeGreaterThan(before * 1.8);
    await expect(page.locator('[data-layer="canvas"]')).toBeAttached();
  });

  test('forced colours: the word is plain system-coloured text and the canvas is hidden', async ({ page }) => {
    await page.emulateMedia({ forcedColors: 'active' });
    await gotoReady(page, '/');
    await expect(live(page)).toBeAttached({ timeout: 15_000 });
    await expect(page.getByTestId('hero-canvas')).toBeHidden();
    await expect(page.locator('[data-word]')).toBeVisible();
    const color = await page.locator('[data-word]').evaluate((e) => getComputedStyle(e, '::after').color);
    expect(color).not.toBe('rgba(0, 0, 0, 0)');
    expect(color).not.toBe('transparent');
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
    const box = (await page.getByTestId('hero-canvas').boundingBox())!;
    for (let x = box.x + 40; x < box.x + box.width - 40; x += 60) await page.mouse.move(x, box.y + box.height * 0.5);
    await page.waitForTimeout(500);
    expect(await frames.read()).toEqual({ raf: 0, draws: 0 });
    await expect(page.locator('[data-show]')).toHaveCount(0);
    const ink = await inkOf(page, await page.getByTestId('hero-canvas').screenshot());
    expect(ink.lit).toBeGreaterThan(0.1); // the final frame, not the empty first frame of the intro
  });

  test('toggling motion on at runtime does not reload and keeps the page working', async ({ page }) => {
    await storePrefs(page, { motion: 'off' });
    await gotoReady(page, '/');
    await expect(live(page)).toBeAttached({ timeout: 15_000 });
    await page.getByRole('button', { name: 'Motion' }).click();
    await expect(page.locator('html')).toHaveAttribute('data-motion', 'on');
    const box = (await page.getByTestId('hero-canvas').boundingBox())!;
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
    expect(await page.getByTestId('hero-canvas').evaluate((c) => c.tabIndex)).toBe(-1);
    await page.getByRole('link', { name: 'See the difference' }).focus();
    await page.keyboard.press('Tab');
    await expect(page.getByRole('link', { name: 'Read the docs' }).first()).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(page.getByRole('link', { name: 'Read the docs' }).first()).not.toBeFocused();
  });

  test('resizing keeps the canvas filled and idle afterwards', async ({ page }) => {
    const frames = await countFrames(page);
    await page.setViewportSize({ width: 1200, height: 800 });
    await gotoReady(page, '/');
    await expect(idle(page)).toBeAttached({ timeout: 15_000 });
    await page.setViewportSize({ width: 700, height: 900 });
    await expect.poll(async () => (await frames.read()).draws, { timeout: 5000 }).toBeGreaterThan(1);
    await page.waitForTimeout(600);
    const ink = await inkOf(page, await page.getByTestId('hero-canvas').screenshot());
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

test.describe('drawn silhouette matches the intended letters', () => {
  const VIEWPORTS = [
    [360, 740],
    [390, 844],
    [412, 915],
    [768, 1024],
    [1440, 900],
  ] as const;
  for (const [width, height] of VIEWPORTS) {
    test(`IoU of the drawn letter cells and a plain black-on-white 'Seyal' at ${width}px is at least 0.9`, async ({ browser }) => {
      const ctx = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: 1, hasTouch: width < 600, isMobile: width < 600 });
      const page = await ctx.newPage();
      await page.addInitScript(() => ((window as unknown as { __cellfieldDebug: boolean }).__cellfieldDebug = true));
      await gotoReady(page, '/');
      await expect(idle(page)).toBeAttached({ timeout: 15_000 });
      const profile = heroProfile(width, height, width < 600);
      const png = (await page.getByTestId('hero-canvas').screenshot()).toString('base64');
      const iou = await page.evaluate(
        async ({ b64, face, sans }) => {
          const info = (window as unknown as { __cellfield: { inspect(): { cols: number; rows: number; cw: number; ch: number; dpr: number; cov: number[] } } }).__cellfield.inspect();
          const { cols, rows, cw, ch, cov } = info;
          let ci = 0, cu = 0, cd = 0, cdu = 0;
          const img = new Image();
          img.src = `data:image/png;base64,${b64}`;
          await img.decode();
          const shot = document.createElement('canvas');
          shot.width = img.width;
          shot.height = img.height;
          const sg = shot.getContext('2d', { willReadFrequently: true })!;
          sg.drawImage(img, 0, 0);
          // Independent intended mask: plain black text on white, fitted to the cell grid, sampled per cell.
          const W = cols * cw;
          const H = rows * ch;
          const probe = document.createElement('canvas');
          probe.width = W;
          probe.height = H;
          const g = probe.getContext('2d', { willReadFrequently: true })!;
          g.fillStyle = '#fff';
          g.fillRect(0, 0, W, H);
          g.fillStyle = '#000';
          g.strokeStyle = '#000';
          g.lineJoin = 'round';
          g.font = `900 200px ${sans}`;
          (g as unknown as { letterSpacing: string }).letterSpacing = `${face.letterSpacing}px`;
          g.lineWidth = face.stroke;
          // find ink bounds of the word at the reference size
          const ref = document.createElement('canvas');
          ref.width = 1400;
          ref.height = 420;
          const rg = ref.getContext('2d', { willReadFrequently: true })!;
          rg.font = g.font;
          (rg as unknown as { letterSpacing: string }).letterSpacing = `${face.letterSpacing}px`;
          rg.lineWidth = face.stroke;
          rg.lineJoin = 'round';
          rg.strokeStyle = '#000';
          rg.fillStyle = '#000';
          rg.strokeText('Seyal', 100, 300);
          rg.fillText('Seyal', 100, 300);
          const rd = rg.getImageData(0, 0, 1400, 420).data;
          let x0 = 1400, x1 = 0, y0 = 420, y1 = 0;
          for (let y = 0; y < 420; y++) for (let x = 0; x < 1400; x++) if ((rd[(y * 1400 + x) * 4 + 3] ?? 0) > 0) { x0 = Math.min(x0, x); x1 = Math.max(x1, x + 1); y0 = Math.min(y0, y); y1 = Math.max(y1, y + 1); }
          const gw = x1 - x0, gh = y1 - y0;
          const areaTop = ch, areaH = H - ch - ch * 1.6;
          const k = Math.min((W * face.fill) / gw, areaH / gh);
          g.setTransform(k, 0, 0, k, (W - gw * k) / 2 + (100 - x0) * k, areaTop + (areaH - gh * k) / 2 + (300 - y0) * k);
          g.strokeText('Seyal', 0, 0);
          g.fillText('Seyal', 0, 0);
          const pd = g.getImageData(0, 0, W, H).data;
          let inter = 0, uni = 0, want = 0, drawnN = 0;
          for (let r = 0; r < rows; r++) for (let c = 0; c < cols; c++) {
            const px = c * cw, py = r * ch;
            if (px + cw > shot.width || py + ch > shot.height) continue; // partly outside the canvas
            let sum = 0, n = 0;
            for (let y = py; y < py + ch; y++) for (let x = px; x < px + cw; x++) { sum += 255 - (pd[(y * W + x) * 4] ?? 255); n++; }
            const intended = sum / n / 255 > 0.5;
            const p = sg.getImageData(px, py, 1, 1).data; // top-left pixel of the cell: its background colour
            // a letter cell has a lit background; the panel is (22,23,27) and the backdrop only draws dim glyphs on it
            const drawn = Math.abs((p[0] ?? 0) - 22) + Math.abs((p[1] ?? 0) - 23) + Math.abs((p[2] ?? 0) - 27) > 90;
            const m = (cov[r * cols + c] ?? 0) > 0.5;
            if (m && intended) ci++;
            if (m || intended) cu++;
            if (m && drawn) cd++;
            if (m || drawn) cdu++;
            if (intended && drawn) inter++;
            if (intended || drawn) uni++;
            if (intended) want++;
            if (drawn) drawnN++;
          }
          return { iou: inter / uni, intended: want, drawn: drawnN, covVsIntended: ci / cu, covVsDrawn: cd / cdu, dims: `${cols}x${rows} cell ${cw}x${ch} shot ${shot.width}x${shot.height}` };
        },
        { b64: png, face: profile, sans: SANS_STACK },
      );
      console.log(`IoU ${width}px: ${iou.iou.toFixed(4)} (intended cells ${iou.intended}, drawn ${iou.drawn}; mask-vs-plain ${iou.covVsIntended.toFixed(4)}, mask-vs-drawn ${iou.covVsDrawn.toFixed(4)}; ${iou.dims})`);
      expect(iou.intended).toBeGreaterThan(100);
      expect(iou.iou).toBeGreaterThanOrEqual(0.9);
      await ctx.close();
    });
  }
});
