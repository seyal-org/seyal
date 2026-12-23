import AxeBuilder from '@axe-core/playwright';
import { expect, test, type BrowserContext, type Page } from '@playwright/test';
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { gotoReady, storePrefs, watchViolations } from './helpers';

// Three builds: the default (analytics off), `out-console` (events printed to the console) and `out-plausible`
// (the plausible adapter with a mock endpoint that this test answers; nothing real is contacted).
const PORT = Number(process.env.E2E_PORT ?? 8768);
const OFF = `http://127.0.0.1:${PORT}`;
const CONSOLE = `http://127.0.0.1:${PORT + 1}`;
const MOCK = `http://127.0.0.1:${PORT + 2}`;
const ENDPOINT = 'https://stats.example.test/api/event';

type Posted = { name: string; url: string; domain: string; referrer?: string; props?: Record<string, unknown> };

/** Records every request that leaves the page's origin, and answers the mock endpoint like the provider does. */
async function watchNetwork(context: BrowserContext, origin: string) {
  const foreign: string[] = [];
  const posted: Posted[] = [];
  const headers: Record<string, string>[] = [];
  context.on('request', (r) => {
    if (new URL(r.url()).origin !== origin && !r.url().startsWith('data:')) foreign.push(`${r.method()} ${r.url()}`);
  });
  await context.route(`${new URL(ENDPOINT).origin}/**`, async (route) => {
    const req = route.request();
    headers.push(await req.allHeaders());
    posted.push(JSON.parse(req.postData() ?? '{}') as Posted);
    await route.fulfill({ status: 202, contentType: 'application/json', headers: { 'access-control-allow-origin': '*' }, body: '{}' });
  });
  return { foreign, posted, headers };
}

async function storage(page: Page) {
  return page.evaluate(() => ({
    cookie: document.cookie,
    local: Object.keys(localStorage).sort(),
    session: Object.keys(sessionStorage),
  }));
}

const root = join(import.meta.dirname, '..');
const filesUnder = (dir: string): string[] =>
  readdirSync(dir).flatMap((n) => (statSync(join(dir, n)).isDirectory() ? filesUnder(join(dir, n)) : [join(dir, n)]));
// Strings that only the analytics trigger or runtime contain (the search dialog's one-line `seyal:evt` dispatch is not one).
const MARKERS = ['[analytics]', 'outbound_github_click', 'AnalyticsTrigger', String.raw`\"provider\":\"`];
/** Every script chunk, plus the home and 404 pages (their inline payload names every client module they load). */
const scan = (dir: string) =>
  filesUnder(join(root, dir))
    .filter((f) => f.endsWith('.js') || /[\\/](index|404)\.html$/.test(f))
    .filter((f) => !/[\\/](privacy)[\\/]/.test(f))
    .flatMap((f) => {
      const text = readFileSync(f, 'utf8');
      return MARKERS.filter((m) => text.includes(m)).map((m) => `${f.slice(root.length + 1)}: ${m}`);
    });

test.describe('analytics code is absent from the default build', () => {
  test('no script chunk or page of out/ contains analytics code or a reference to it', () => {
    expect(scan('out')).toEqual([]);
    expect(readFileSync(join(root, 'out/index.html'), 'utf8')).not.toMatch(/analytics/i);
  });
  test('the scan can fail: the configured builds contain the markers', () => {
    expect(scan('out-plausible').some((h) => h.endsWith('outbound_github_click'))).toBe(true);
    expect(scan('out-plausible').some((h) => h.endsWith(String.raw`\"provider\":\"`))).toBe(true);
    expect(scan('out-console').some((h) => h.endsWith('[analytics]'))).toBe(true);
  });
});

test.describe('analytics off (default build)', () => {
  test.use({ baseURL: OFF });

  test('no request leaves the origin, nothing is stored but the two preferences', async ({ context, page }) => {
    const net = await watchNetwork(context, OFF);
    const watch = await watchViolations(page);
    await gotoReady(page, '/');
    await page.keyboard.press('Shift');
    await page.keyboard.press('Control+k');
    await page.keyboard.press('Escape');
    await page.getByRole('link', { name: 'Privacy' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Privacy' })).toBeVisible();
    await page.getByRole('button', { name: 'Light theme' }).click();
    await page.waitForTimeout(2600); // past the loader's two seconds: there is no loader to fire
    expect(net.foreign).toEqual([]);
    expect(net.posted).toEqual([]);
    expect(await watch.violations()).toEqual([]);
    const s = await storage(page);
    expect(s.cookie).toBe('');
    expect(s.local.every((k) => k === 'seyal.theme' || k === 'seyal.motion')).toBe(true);
    expect(s.session).toEqual([]);
    expect(await context.cookies()).toEqual([]);
    // No analytics chunk is even requested when nothing is configured.
    expect(await page.evaluate(() => performance.getEntriesByType('resource').map((e) => e.name).filter((n) => /analytics|stats/.test(n)))).toEqual([]);
  });

  test('the privacy page says counting is off', async ({ page }) => {
    await gotoReady(page, '/privacy/');
    await expect(page.getByText('This website does not count visits.')).toBeVisible();
    await expect(page.getByRole('region', { name: 'The Seyal app' })).toContainText('The Seyal app collects no telemetry or analytics.');
  });
});

test.describe('privacy page accessibility and layout', () => {
  test.use({ baseURL: OFF });
  for (const theme of ['dark', 'light'] as const) {
    for (const width of [390, 1440] as const) {
      test(`axe, ${theme}, ${width}px`, async ({ page }, testInfo) => {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
        await storePrefs(page, { theme });
        await gotoReady(page, '/privacy/');
        await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
        const results = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa', 'wcag22aa']).analyze();
        expect(results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(', ')}`)).toEqual([]);
        // No horizontal scroll of the page itself (the table scrolls inside its own region).
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
        await testInfo.attach(`privacy-${theme}-${width}`, { body: await page.screenshot({ fullPage: true }), contentType: 'image/png' });
        if (process.env.PRIVACY_SHOTS) await page.screenshot({ path: `${process.env.PRIVACY_SHOTS}/privacy-${theme}-${width}.png`, fullPage: true });
      });
    }
  }
});

test.describe('console adapter', () => {
  test.use({ baseURL: CONSOLE });

  test('prints the expected events, with zero CSP violations and zero foreign requests', async ({ context, page }) => {
    const net = await watchNetwork(context, CONSOLE);
    const watch = await watchViolations(page);
    const lines: string[] = [];
    page.on('console', (m) => m.text().startsWith('[analytics]') && lines.push(m.text().slice('[analytics] '.length)));
    await gotoReady(page, '/');
    await page.keyboard.press('Shift');
    await expect.poll(() => lines.length).toBe(1);
    await page.keyboard.press('Control+k');
    await expect(page.getByRole('dialog', { name: 'Jump to anything' })).toBeVisible();
    await page.keyboard.type('secret words');
    await page.keyboard.press('Escape');
    await page.getByRole('link', { name: 'Privacy' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Privacy' })).toBeVisible();
    await expect.poll(() => lines.length).toBe(3);
    const events = lines.map((l) => JSON.parse(l) as { name: string; url: string; props: object });
    expect(events.map((e) => [e.name, new URL(e.url).pathname])).toEqual([
      ['pageview', '/'],
      ['docs_search_open', '/'],
      ['pageview', '/privacy/'],
    ]);
    expect(lines.join('')).not.toContain('secret');
    expect(net.foreign).toEqual([]);
    expect(await watch.violations()).toEqual([]);
    expect(await context.cookies()).toEqual([]);
  });

  test('counts a language hover once per page view', async ({ page }) => {
    const lines: string[] = [];
    page.on('console', (m) => m.text().startsWith('[analytics]') && lines.push(m.text()));
    await gotoReady(page, '/');
    await page.keyboard.press('Shift');
    await expect.poll(() => lines.length).toBe(1);
    // The page no longer has the names list that carried this event, so the hover logic is exercised on stand-in elements.
    await page.evaluate(() => {
      const ul = document.createElement('ul');
      ul.innerHTML = ['ja', 'ta', 'ar', 'hi', 'ko'].map((c) => `<li data-evt="language_hover" data-evt-script="${c}" style="padding:12px">${c}</li>`).join('');
      document.body.prepend(ul);
    });
    const items = page.locator('li[data-evt="language_hover"]');
    await items.nth(3).hover();
    await items.nth(4).hover();
    await expect.poll(() => lines.filter((l) => l.includes('language_hover')).length).toBe(1);
    await page.waitForTimeout(300);
    expect(lines.filter((l) => l.includes('language_hover'))).toHaveLength(1);
    expect(lines.find((l) => l.includes('language_hover'))).toMatch(/"props":\{"script":"[A-Za-z-]+"\}/);
  });

  test('reports web vitals once, when the page is hidden', async ({ page }) => {
    const lines: string[] = [];
    page.on('console', (m) => m.text().startsWith('[analytics]') && lines.push(m.text()));
    await gotoReady(page, '/');
    // Chromium stops recording largest-contentful-paint after the first input, so the entry must exist before any key is pressed.
    await page.evaluate(
      () =>
        new Promise<void>((done) => {
          new PerformanceObserver((l) => l.getEntries().length > 0 && done()).observe({ type: 'largest-contentful-paint', buffered: true });
        }),
    );
    await page.keyboard.press('Shift');
    await expect.poll(() => lines.length).toBeGreaterThan(0);
    await page.evaluate(() => {
      Object.defineProperty(document, 'visibilityState', { value: 'hidden', configurable: true });
      document.dispatchEvent(new Event('visibilitychange'));
      document.dispatchEvent(new Event('visibilitychange'));
    });
    await expect.poll(() => lines.filter((l) => l.includes('"web_vitals"')).length).toBeGreaterThan(0);
    const vitals = lines.filter((l) => l.includes('"web_vitals"')).map((l) => JSON.parse(l.slice('[analytics] '.length)) as { props: { metric: string; value: number } });
    const metrics = vitals.map((v) => v.props.metric);
    expect(new Set(metrics).size).toBe(metrics.length);
    expect(metrics).toContain('LCP');
    for (const v of vitals) expect(Number.isInteger(v.props.value)).toBe(true);
  });
});

test.describe('plausible adapter against a mock endpoint', () => {
  test.use({ baseURL: MOCK });

  test('sends exactly the expected events, nothing else leaves the origin, no cookies or storage', async ({ context, page }) => {
    const net = await watchNetwork(context, MOCK);
    const watch = await watchViolations(page);
    await gotoReady(page, '/?utm=1&q=secret#top');
    await page.keyboard.press('Shift');
    await expect.poll(() => net.posted.length).toBe(1);
    await page.getByRole('link', { name: 'Privacy' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Privacy' })).toBeVisible();
    await expect.poll(() => net.posted.length).toBe(2);
    await page.waitForTimeout(1200);
    expect(net.posted).toEqual([
      { name: 'pageview', url: `${MOCK}/`, domain: 'example.org' },
      { name: 'pageview', url: `${MOCK}/privacy/`, domain: 'example.org' },
    ]);
    expect(JSON.stringify(net.posted)).not.toMatch(/secret|utm|#top|\?/);
    expect(net.foreign.every((f) => f.startsWith('POST https://stats.example.test/api/event'))).toBe(true);
    expect(net.foreign).toHaveLength(2);
    for (const h of net.headers) {
      expect(h['content-type']).toBe('text/plain');
      expect(h['cookie']).toBeUndefined();
    }
    expect(await watch.violations()).toEqual([]);
    expect(await context.cookies()).toEqual([]);
    const s = await storage(page);
    expect(s.cookie).toBe('');
    expect(s.local).toEqual([]);
    expect(s.session).toEqual([]);
  });

  test('counts the landing page even when the visitor clicks on at once', async ({ context, page }) => {
    const net = await watchNetwork(context, MOCK);
    await page.goto('/');
    await page.getByRole('link', { name: 'Privacy' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Privacy' })).toBeVisible();
    await expect.poll(() => net.posted.length).toBe(2);
    expect(net.posted.map((e) => new URL(e.url).pathname)).toEqual(['/', '/privacy/']);
  });

  test('the privacy page switch stops counting, stores only seyal.analytics=off, and undoes cleanly', async ({ context, page }) => {
    const net = await watchNetwork(context, MOCK);
    await gotoReady(page, '/privacy/');
    await page.keyboard.press('Shift');
    await expect.poll(() => net.posted.length).toBe(1);
    expect((await storage(page)).local).toEqual([]);
    const sw = page.getByRole('switch', { name: "Don't count my visits" });
    await expect(sw).toHaveAttribute('aria-checked', 'false');
    await sw.click();
    await expect(sw).toHaveAttribute('aria-checked', 'true');
    expect((await storage(page)).local).toEqual(['seyal.analytics']);
    expect(await page.evaluate(() => localStorage.getItem('seyal.analytics'))).toBe('off');
    await page.goto('/');
    await page.keyboard.press('Shift');
    await page.waitForTimeout(1500);
    expect(net.posted).toHaveLength(1);
    await gotoReady(page, '/privacy/');
    await page.getByRole('switch', { name: "Don't count my visits" }).click();
    expect((await storage(page)).local).toEqual([]);
    // Counting resumes with the next event (this page's own pageview was already skipped).
    await page.keyboard.press('Control+k');
    await expect.poll(() => net.posted.map((e) => e.name)).toEqual(['pageview', 'docs_search_open']);
  });

  for (const theme of ['dark', 'light'] as const) {
    test(`axe on the privacy page with the switch, ${theme}, 390px`, async ({ page }) => {
      await page.setViewportSize({ width: 390, height: 844 });
      await storePrefs(page, { theme });
      await gotoReady(page, '/privacy/');
      await expect(page.getByRole('switch')).toBeVisible();
      const results = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa', 'wcag22aa']).analyze();
      expect(results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(', ')}`)).toEqual([]);
    });
  }

  test('counts a GitHub link by kind', async ({ context, page }) => {
    const net = await watchNetwork(context, MOCK);
    await context.route('https://github.com/**', (r) => r.fulfill({ status: 200, body: 'ok', contentType: 'text/html' }));
    await gotoReady(page, '/privacy/');
    await page.keyboard.press('Shift');
    await expect.poll(() => net.posted.length).toBe(1);
    await page.getByRole('link', { name: 'issue tracker' }).click();
    await expect.poll(() => net.posted.some((e) => e.name === 'outbound_github_click')).toBe(true);
    expect(net.posted.find((e) => e.name === 'outbound_github_click')?.props).toEqual({ kind: 'issues' });
  });

  for (const [label, init] of [
    ['Global Privacy Control', () => Object.defineProperty(Navigator.prototype, 'globalPrivacyControl', { get: () => true, configurable: true })],
    ['Do Not Track', () => Object.defineProperty(Navigator.prototype, 'doNotTrack', { get: () => '1', configurable: true })],
  ] as const) {
    test(`${label} on: nothing is sent`, async ({ context, page }) => {
      const net = await watchNetwork(context, MOCK);
      await page.addInitScript(init);
      await gotoReady(page, '/');
      await page.keyboard.press('Shift');
      await page.keyboard.press('Control+k');
      await page.keyboard.press('Escape');
      await page.getByRole('link', { name: 'Privacy' }).click();
      await expect(page.getByRole('heading', { level: 1, name: 'Privacy' })).toBeVisible();
      await page.waitForTimeout(2600);
      expect(net.posted).toEqual([]);
      expect(net.foreign).toEqual([]);
    });
  }

  test('the connect policy allows the endpoint and blocks any other origin', async ({ context, page }) => {
    await watchNetwork(context, MOCK);
    const watch = await watchViolations(page);
    await gotoReady(page, '/');
    const csp = await page.locator('meta[http-equiv="Content-Security-Policy"]').getAttribute('content');
    expect(csp).toContain("connect-src 'self' https://stats.example.test;");
    await page.evaluate(() => fetch('https://other.example.test/x').catch(() => 'blocked'));
    await expect.poll(async () => (await watch.violations()).filter((v) => v.startsWith('connect-src'))).toHaveLength(1);
  });

  test('the privacy page names the provider, region and endpoint host', async ({ page }) => {
    await gotoReady(page, '/privacy/');
    await expect(page.getByText('This website counts visits without cookies.')).toBeVisible();
    const site = page.getByRole('region', { name: 'This website' });
    await expect(site).toContainText('European Union');
    await expect(site).toContainText('stats.example.test');
    await expect(page.getByRole('region', { name: 'The provider' })).toContainText('30 days');
  });
});

test.describe('default build policy', () => {
  test.use({ baseURL: OFF });
  test('connect-src is self only when analytics is not configured', async ({ page }) => {
    await gotoReady(page, '/');
    const csp = await page.locator('meta[http-equiv="Content-Security-Policy"]').getAttribute('content');
    expect(csp).toContain("connect-src 'self';");
    expect(csp).not.toContain('stats.example.test');
  });
});
