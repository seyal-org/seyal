import type { Page } from '@playwright/test';
import { PAGES } from '../site/nav.ts';
import { PENDING_ROUTES } from '../site/pending-routes.ts';

// Routes that the registry lists but later slices build: the router prefetches them and gets a 404 until then.
const PENDING = new Set(PAGES.map((p) => p.href));

/** Collects CSP violations and console errors from the first byte of a page. */
/** `selfPath` is a page that is expected to answer 404 itself (the not-found page). */
export async function watchViolations(page: Page, selfPath?: string) {
  await page.addInitScript(() => {
    const w = window as unknown as { __csp: string[] };
    w.__csp = [];
    document.addEventListener('securitypolicyviolation', (e) => w.__csp.push(`${e.violatedDirective} ${e.blockedURI}`));
  });
  const errors: string[] = [];
  page.on('console', (m) => {
    // The failing URL is not in the message; failed responses are checked below instead.
    if (m.type() === 'error' && !/Failed to load resource/.test(m.text())) errors.push(m.text());
  });
  page.on('response', (r) => {
    if (r.status() >= 400 && !PENDING.has(new URL(r.url()).pathname) &&
      !PENDING_ROUTES.some((p) => new URL(r.url()).pathname.startsWith(p.prefix)) && new URL(r.url()).pathname !== selfPath) {
      errors.push(`${r.status()} ${r.url()}`);
    }
  });
  page.on('pageerror', (e) => errors.push(String(e)));
  return {
    errors,
    violations: () => page.evaluate(() => (window as unknown as { __csp: string[] }).__csp),
  };
}

export async function storePrefs(page: Page, prefs: { theme?: string; motion?: string }) {
  await page.addInitScript((p) => {
    if (p.theme) localStorage.setItem('seyal.theme', p.theme);
    if (p.motion) localStorage.setItem('seyal.motion', p.motion);
  }, prefs);
}

/**
 * Navigate and wait until React has attached its handlers (the provider sets `data-ready` on <html>).
 * Keys and clicks sent earlier are lost, which made these tests flaky.
 */
export async function gotoReady(page: Page, url: string) {
  const response = await page.goto(url);
  await page.locator('html[data-ready]').waitFor({ state: 'attached' });
  return response;
}

export async function reloadReady(page: Page) {
  await page.reload();
  await page.locator('html[data-ready]').waitFor({ state: 'attached' });
}
