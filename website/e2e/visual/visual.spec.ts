import { BLOG_ENABLED } from '../../site/flags';
import { expect, test, type Page } from '@playwright/test';
import { gotoReady, storePrefs } from '../helpers';

// Visual regression (npm run e2e:visual:docker). Baselines live in e2e/visual/__screenshots__ and are only valid inside the
// pinned Playwright container (README, "Visual regression"). Update them with `npm run e2e:visual:docker -- --update-snapshots`,
// look at every changed image in the diff, and never refresh one to make a failure go away.
//
// Determinism:
//  - motion is stored as "off", so the board shows its final state and the hero draws its final frame once, with no intro;
//  - the hero's WebGL layer is masked (software GL output is the one pixel source that differs between machines); its
//    static layer is checked by the no-JS layout and the default e2e suite;
//  - the build line in the footer ("Describes build: main @ sha") changes per commit and is masked;
//  - lazy images are loaded by scrolling through the page before the shot.

if (process.env.E2E_VISUAL_ANY_OS !== '1' && process.platform !== 'linux') {
  throw new Error('Visual baselines are valid only inside the pinned container: run `npm run e2e:visual:docker` (or set E2E_VISUAL_ANY_OS=1 for a throwaway local look).');
}

const PAGES = [
  ['home', '/'],
  ['features', '/features/'],
  ['docs', '/docs/start/quick-start/'],
  ...(BLOG_ENABLED ? ([['blog-post', '/blog/why-the-window-is-only-a-client/']] as const) : []),
  ['download', '/download/'],
  ['privacy', '/privacy/'],
] as const;
const SIZES = [
  ['390', { width: 390, height: 844 }],
  ['1440', { width: 1440, height: 900 }],
] as const;

async function settle(page: Page) {
  await page.evaluate(async () => {
    for (let y = 0; y < document.body.scrollHeight; y += 600) {
      window.scrollTo(0, y);
      await new Promise((r) => setTimeout(r, 40));
    }
    window.scrollTo(0, 0);
    // Images inside closed feature rows are not rendered and never load; only the ones on screen are waited for.
    await Promise.all([...document.images].map((i) => (i.complete || !i.checkVisibility() ? null : new Promise((r) => { i.onload = i.onerror = r; }))));
  });
  await page.evaluate(() => document.fonts.ready);
}

const masks = (page: Page) => [page.locator('[data-layer]'), page.getByText(/^Describes build:/)];

for (const theme of ['dark', 'light'] as const) {
  for (const [sizeName, viewport] of SIZES) {
    for (const [name, route] of PAGES) {
      test(`${name} ${theme} ${sizeName}`, async ({ page }) => {
        await storePrefs(page, { theme, motion: 'off' });
        await page.setViewportSize(viewport);
        await gotoReady(page, route);
        await settle(page);
        await expect(page).toHaveScreenshot(`${name}-${theme}-${sizeName}.png`, { fullPage: true, mask: await masks(page) });
      });
    }
  }
}

test('home hero and board under forced colors (1440, dark)', async ({ browser }) => {
  const ctx = await browser.newContext({ forcedColors: 'active', viewport: { width: 1440, height: 900 }, reducedMotion: 'reduce' });
  const page = await ctx.newPage();
  await gotoReady(page, '/');
  await settle(page);
  await expect(page).toHaveScreenshot('hero-forced-colors.png', { mask: await masks(page) });
  await expect(page.locator('#needs-you')).toHaveScreenshot('board-forced-colors.png');
  await ctx.close();
});
