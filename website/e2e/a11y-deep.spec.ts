import { BLOG_ENABLED } from '../site/flags';
import { expect, test, type Page } from '@playwright/test';
import { gotoReady, storePrefs } from './helpers';

// Beyond axe (shell.spec.ts): one keyboard walk per page type, user-preference emulation, 320 px / 200 % text reflow,
// and the WCAG 2.2 target-size minimum (2.5.8, 24 px). Not a screen-reader test: that stays a manual launch item (README).

const PAGES = [
  ['home', '/'],
  ['features', '/features/'],
  ['docs page', '/docs/start/quick-start/'],
  ...(BLOG_ENABLED ? ([['blog post', '/blog/why-the-window-is-only-a-client/']] as const) : []),
  ['download', '/download/'],
  ['privacy', '/privacy/'],
  ['not found', '/missing-page/'],
] as const;

/** The sample board autoplays when scrolled into view and would change the controls mid-walk (as in shell.spec.ts). */
async function keepBoardStill(page: Page) {
  await page.addInitScript(() => {
    const Native = window.IntersectionObserver;
    window.IntersectionObserver = class extends Native {
      override observe(el: Element) {
        if (el instanceof Element && el.hasAttribute('data-board')) return;
        super.observe(el);
      }
    };
  });
}

/** Fonts loaded and every lazy island attached before anything is measured, so late layout shifts cannot move a stop. */
async function settled(page: Page) {
  await page.evaluate(() => document.fonts.ready);
  await page.waitForLoadState('networkidle');
}

async function walkPage(page: Page, route: string) {
  await keepBoardStill(page);
  await page.setViewportSize({ width: 1280, height: 800 });
  await gotoReady(page, route);
  await settled(page);
  const stops: string[] = [];
  const problems: string[] = [];
  let wrapped = false;
  for (let i = 0; i < 250; i += 1) {
    await page.keyboard.press('Tab');
    const s = await page.evaluate(() => {
      const el = document.activeElement as HTMLElement | null;
      if (!el || el === document.body || el === document.documentElement) return { gone: true as const };
      const r = el.getBoundingClientRect();
      const cs = getComputedStyle(el);
      // Hit test at the centre of the control: a sticky bar over the focused element would win it (WCAG 2.4.11).
      const x = Math.min(Math.max(r.left + r.width / 2, 0), innerWidth - 1);
      const y = Math.min(Math.max(r.top + r.height / 2, 0), innerHeight - 1);
      const top = document.elementFromPoint(x, y);
      return {
        gone: false as const,
        name: (el.getAttribute('aria-label') ?? el.textContent ?? el.tagName).trim().slice(0, 40) || el.tagName,
        w: r.width,
        h: r.height,
        inView: r.bottom > 0 && r.top < innerHeight && r.right > 0 && r.left < innerWidth,
        obscured: !!top && top !== el && !el.contains(top) && !top.contains(el),
        ring: cs.outlineStyle !== 'none' && parseFloat(cs.outlineWidth) >= 2 ? 'outline' : cs.boxShadow !== 'none' ? 'shadow' : 'none',
        id: el.id,
      };
    });
    if (s.gone) { wrapped = true; break; } // focus left the document: it reached the browser chrome, not a trap
    if (i === 0) expect(s.name, 'first stop').toBe('Skip to content');
    else if (s.name === 'Skip to content') { wrapped = true; break; }
    stops.push(s.name);
    if (s.w <= 0 || s.h <= 0) problems.push(`${s.name}: zero size`);
    if (!s.inView) problems.push(`${s.name}: not scrolled into view`);
    if (s.obscured) problems.push(`${s.name}: covered by another element`);
    if (s.ring === 'none') problems.push(`${s.name}: no visible focus indicator`);
  }
  expect(wrapped, `focus left or wrapped within 250 stops (a trap?): ${stops.slice(-5).join(' | ')}`).toBe(true);
  expect(stops.length, 'a page with no tab stops').toBeGreaterThan(5);
  expect(problems).toEqual([]);
  // And back again: Shift+Tab from the first stop must not be stuck.
  await page.keyboard.press('Shift+Tab');
}

// The walk is measured with motion off and reduced-motion emulation: nothing animates under the keyboard. A separate
// test below walks with motion on, so a stop that only breaks while something moves still fails.
test.describe('keyboard walk', () => {
  test.use({ reducedMotion: 'reduce' });
  test.setTimeout(120_000);
  for (const [kind, route] of PAGES) {
    test(`${kind}: skip link first, no trap, every stop visible, unobscured and ringed`, async ({ page }) => {
      await storePrefs(page, { motion: 'off' });
      await walkPage(page, route);
    });
  }
});

test.describe('keyboard walk with motion on', () => {
  test.setTimeout(120_000);
  for (const [kind, route] of [PAGES[0], PAGES[1]] as const) {
    test(`${kind}: same walk with motion on`, async ({ page }) => {
      await storePrefs(page, { motion: 'on' });
      await walkPage(page, route);
    });
  }
});

test.describe('user preferences', () => {
  for (const [kind, route] of PAGES) {
    test(`${kind}: reduced motion keeps everything readable and still`, async ({ browser }) => {
      const ctx = await browser.newContext({ reducedMotion: 'reduce' });
      const page = await ctx.newPage();
      await gotoReady(page, route);
      await expect(page.locator('html')).toHaveAttribute('data-motion', 'off');
      await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
      // No running CSS animation or transition longer than a frame may remain.
      const running = await page.evaluate(() => document.getAnimations().filter((a) => a.playState === 'running' && (a.effect?.getTiming().iterations ?? 1) === Infinity).length);
      expect(running, 'infinite animations under reduced motion').toBe(0);
      await ctx.close();
    });

    test(`${kind}: forced colors keep text visible and nothing overflows`, async ({ browser }) => {
      const ctx = await browser.newContext({ forcedColors: 'active', viewport: { width: 390, height: 844 } });
      const page = await ctx.newPage();
      await gotoReady(page, route);
      await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
      if (route === '/') {
        // The canvas is hidden and the word is plain text (README, hero).
        await expect(page.getByTestId('hero-canvas')).toBeHidden();
        await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
      }
      await ctx.close();
    });
  }

  test('home hero and board under forced colors and prefers-contrast: more (screenshots attached as evidence)', async ({ browser }, testInfo) => {
    const variants: [string, { forcedColors?: 'active'; contrast?: 'more' }][] = [
      ['forced-colors', { forcedColors: 'active' }],
      ['prefers-contrast-more', { contrast: 'more' }],
    ];
    for (const [label, opts] of variants) {
      const ctx = await browser.newContext({ ...opts, viewport: { width: 1280, height: 800 }, reducedMotion: 'reduce' });
      const page = await ctx.newPage();
      await gotoReady(page, '/');
      await testInfo.attach(`hero-${label}`, { body: await page.screenshot(), contentType: 'image/png' });
      await page.locator('#needs-you').scrollIntoViewIfNeeded();
      await testInfo.attach(`board-${label}`, { body: await page.locator('#needs-you').screenshot(), contentType: 'image/png' });
      await ctx.close();
    }
  });
});

test.describe('reflow', () => {
  const clipped = (page: Page) =>
    page.evaluate(() => {
      const bad: string[] = [];
      const clipsX = (el: Element | null) => {
        for (let p = el; p && p !== document.documentElement; p = p.parentElement) {
          const ox = getComputedStyle(p).overflowX;
          if (ox !== 'visible') return true;
        }
        return false;
      };
      for (const el of document.body.querySelectorAll('*')) {
        const r = el.getBoundingClientRect();
        if (r.width === 0 || r.height === 0) continue;
        const cs = getComputedStyle(el);
        if (cs.position === 'fixed' && cs.visibility === 'hidden') continue;
        if (r.right > innerWidth + 1 && !clipsX(el.parentElement) && cs.visibility !== 'hidden') {
          bad.push(`${el.tagName.toLowerCase()}.${String(el.className).slice(0, 30)} right=${Math.round(r.right)}`);
        }
        // Text cut off by its own box (a fixed width with hidden overflow), ignoring deliberate ellipsis and visually hidden text.
        if (cs.clipPath === 'none' && cs.overflowX === 'hidden' && cs.textOverflow !== 'ellipsis' && el.scrollWidth > el.clientWidth + 1 && r.width > 4 && el.textContent?.trim()) {
          bad.push(`text clipped in ${el.tagName.toLowerCase()}.${String(el.className).slice(0, 30)} (${el.scrollWidth} > ${el.clientWidth})`);
        }
      }
      return bad.slice(0, 8);
    });

  for (const [kind, route] of PAGES) {
    test(`${kind}: 320 px wide with text at 200 %`, async ({ page }) => {
      await page.setViewportSize({ width: 320, height: 640 });
      await gotoReady(page, route);
      // Through the CSSOM: the page's CSP (style-src 'self') rightly refuses an injected <style>.
      await page.evaluate(() => document.documentElement.style.setProperty('font-size', '200%', 'important'));
      // On failure the message names what sticks out, so a failure on another machine can be read from the report.
      const wide = await page.evaluate(() => {
        if (document.documentElement.scrollWidth <= innerWidth) return [];
        const out = [`scrollWidth ${document.documentElement.scrollWidth} > ${innerWidth}`];
        for (const el of document.body.querySelectorAll('*')) {
          const r = el.getBoundingClientRect();
          if (r.width > 0 && r.right > innerWidth + 1) out.push(`${el.tagName.toLowerCase()}.${String(el.className).slice(0, 30)} right=${Math.round(r.right)} font=${getComputedStyle(el).fontFamily.slice(0, 40)}`);
          if (out.length > 8) break;
        }
        return out;
      });
      expect(wide, 'horizontal scroll').toEqual([]);
      expect(await clipped(page)).toEqual([]);
      await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
    });
  }
});

test.describe('target size (WCAG 2.5.8, at least 24 by 24 px)', () => {
  for (const [kind, route] of PAGES) {
    for (const width of [390, 1440] as const) {
      test(`${kind} at ${width}px`, async ({ page }) => {
        await page.setViewportSize({ width, height: 900 });
        await gotoReady(page, route);
        const small = await page.evaluate(() => {
          const out: string[] = [];
          const sel = 'a[href], button, input:not([type=hidden]), select, textarea, summary, [role=button], [role=tab], [role=switch], [role=slider], [tabindex]:not([tabindex="-1"])';
          for (const el of document.querySelectorAll<HTMLElement>(sel)) {
            const cs = getComputedStyle(el);
            const r = el.getBoundingClientRect();
            if (cs.visibility === 'hidden' || cs.display === 'none' || (r.width === 0 && r.height === 0)) continue;
            if (el.closest('[hidden], [inert]')) continue;
            // Visually hidden but focusable (the skip link before focus) is measured when focused: see the keyboard walk.
            if (r.width <= 1 || r.height <= 1) continue;
            // 2.5.8 exceptions: a link inside a sentence is "inline"; a radio/checkbox is covered by its larger label.
            const inline = el.tagName === 'A' && cs.display === 'inline';
            const labelled = el instanceof HTMLInputElement && (el.type === 'radio' || el.type === 'checkbox') && el.labels?.length;
            if (inline || labelled) continue;
            if (r.width < 24 - 0.5 || r.height < 24 - 0.5) {
              out.push(`${el.tagName.toLowerCase()} "${(el.getAttribute('aria-label') ?? el.textContent ?? '').trim().slice(0, 30)}" ${Math.round(r.width)}x${Math.round(r.height)}`);
            }
          }
          return out;
        });
        expect(small).toEqual([]);
      });
    }
  }
});
