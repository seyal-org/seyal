import { expect, test, type Page } from '@playwright/test';
import { gotoReady } from './helpers';

// Layout stability and an interaction-latency proxy on the built site, in Chromium (SwiftShader, no GPU: real devices differ).
// CLS is the session-window value over load, 3 s of settling and a scroll to the bottom. The Lighthouse gates (npm run lhci)
// are the throttled lab numbers; these are the unthrottled regression tests.

const CLS_BUDGET = 0.02;
const PAGES = ['/', '/features/', '/docs/start/quick-start/', '/download/'];

async function observeShifts(page: Page) {
  await page.addInitScript(() => {
    const w = window as unknown as { __cls: number; __shifts: string[] };
    w.__cls = 0;
    w.__shifts = [];
    new PerformanceObserver((list) => {
      for (const e of list.getEntries() as unknown as { value: number; hadRecentInput: boolean; sources?: { node?: Node }[] }[]) {
        if (e.hadRecentInput) continue;
        w.__cls += e.value;
        w.__shifts.push(`${e.value.toFixed(4)} ${(e.sources ?? []).map((s) => (s.node as Element | undefined)?.nodeName ?? '?').join(',')}`);
      }
    }).observe({ type: 'layout-shift', buffered: true });
  });
}

for (const width of [390, 1440] as const) {
  for (const route of PAGES) {
    test(`CLS stays within ${CLS_BUDGET} on ${route} at ${width}px`, async ({ page }, testInfo) => {
      await observeShifts(page);
      await page.setViewportSize({ width, height: 900 });
      await gotoReady(page, route);
      await page.waitForTimeout(3500);
      await page.evaluate(async () => {
        for (let y = 0; y < document.body.scrollHeight; y += 700) {
          window.scrollTo(0, y);
          await new Promise((r) => setTimeout(r, 60));
        }
      });
      await page.waitForTimeout(500);
      const { cls, shifts } = await page.evaluate(() => {
        const w = window as unknown as { __cls: number; __shifts: string[] };
        return { cls: w.__cls, shifts: w.__shifts };
      });
      testInfo.annotations.push({ type: 'cls', description: `${route} ${width}px: ${cls.toFixed(4)}` });
      expect(cls, shifts.join('; ')).toBeLessThanOrEqual(CLS_BUDGET);
    });
  }
}

test('interaction latency proxy: palette, theme and motion toggles respond within one slow frame budget', async ({ page }, testInfo) => {
  await page.addInitScript(() => {
    const w = window as unknown as { __ev: number[] };
    w.__ev = [];
    new PerformanceObserver((list) => {
      for (const e of list.getEntries()) w.__ev.push(e.duration);
    }).observe({ type: 'event', durationThreshold: 16, buffered: true } as PerformanceObserverInit);
  });
  await gotoReady(page, '/');
  await page.waitForTimeout(3500);
  await page.keyboard.press('Control+Shift+P');
  await expect(page.getByRole('dialog')).toBeVisible();
  await page.keyboard.press('Escape');
  await page.getByRole('button', { name: 'Light theme' }).click();
  await page.getByRole('button', { name: 'Motion' }).click();
  await page.waitForTimeout(500);
  const ev = await page.evaluate(() => (window as unknown as { __ev: number[] }).__ev);
  const worst = Math.max(0, ...ev);
  testInfo.annotations.push({ type: 'worst-event-ms', description: String(worst) });
  // Field INP target is 200 ms (RUM). This runs beside a whole parallel suite on software GL (560 ms was seen at a load average of
  // 95), so it only guards against a gross regression; the throttled TBT gate in `npm run lhci` is the real lab check.
  expect(worst).toBeLessThan(1500);
});
