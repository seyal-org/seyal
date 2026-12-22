import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { render } from '@testing-library/react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import AboutPage from '@/app/about/page';
import FaqPage from '@/app/faq/page';
import Home from '@/app/page';
import SecurityPage from '@/app/security/page';
import { ChangelogBody } from '@/components/info/ChangelogBody';
import { DownloadBody } from '@/components/info/DownloadBody';
import { Footer } from '@/components/chrome/Footer';
import { PrefsProvider } from '@/components/chrome/PrefsProvider';
import { REPO_URL } from '@site/nav.ts';
import { PENDING_ROUTES } from '@site/pending-routes.ts';
import type { Release } from '@site/releases-schema.ts';

const appDir = join(process.cwd(), 'src', 'app');
const built = (route: string) =>
  existsSync(join(appDir, ...route.split('/').filter(Boolean), 'page.tsx'));
const isKnownRoute = (route: string) => built(route) || PENDING_ROUTES.some((p) => route.startsWith(p.prefix));
// The exported site ends internal links with '/'; the test renderers do not add it.
const slash = (h: string) => h.replace(/\/?(#.*)?$/, '/$1');

const r = (tag: string, state: Release['state']): Release => ({ tag, date: '2026-12-30', commit: 'abc123456', state });
const none = [r('v2026.12.22', 'draft')];
const beta = [r('v2027.01.05', 'beta')];
const stable = [r('v2027.02.01', 'stable'), r('v2027.01.05', 'beta')];

describe('links on Home', () => {
  const home = () =>
    render(
      <PrefsProvider>
        <Home />
      </PrefsProvider>,
    ).container;
  const hrefsOf = (c: HTMLElement) => [...c.querySelectorAll('a[href]')].map((a) => a.getAttribute('href') ?? '');

  it('every internal link is a built route, a pending route (pending-routes.ts) or an anchor on this page', () => {
    const hrefs = hrefsOf(home());
    const internal = hrefs.filter((h) => h.startsWith('/'));
    expect(internal.length).toBeGreaterThan(3);
    for (const h of internal) expect(isKnownRoute(slash(h).replace(/#.*$/, '')), h).toBe(true);
    for (const h of hrefs.filter((x) => x.startsWith('#'))) expect(document.getElementById(h.slice(1)), h).not.toBeNull();
  });

  it('every external link goes to the repository, with rel noopener', () => {
    const ext = [...home().querySelectorAll('a[href^="http"]')];
    expect(ext.length).toBeGreaterThan(0);
    for (const a of ext) {
      expect(a.getAttribute('href')).toMatch(new RegExp(`^${REPO_URL}`));
      expect(a.getAttribute('rel')).toMatch(/noopener/);
    }
  });

  it('the closing section links /download/ and /docs/', () => {
    expect(hrefsOf(home()).map(slash)).toEqual(expect.arrayContaining(['/download/', '/docs/']));
  });

  it('a mistyped internal route is not known (failing fixture)', () => {
    expect(isKnownRoute('/dowload/')).toBe(false);
  });
});

const pages: Record<string, string> = {
  download: renderToStaticMarkup(<DownloadBody state="no-public-release" releases={none} />),
  downloadBeta: renderToStaticMarkup(<DownloadBody state="preview-available" releases={beta} />),
  downloadStable: renderToStaticMarkup(<DownloadBody state="stable" releases={stable} />),
  changelog: renderToStaticMarkup(<ChangelogBody releases={none} />),
  faq: renderToStaticMarkup(<FaqPage />),
  security: renderToStaticMarkup(<SecurityPage />),
  about: renderToStaticMarkup(<AboutPage />),
  footer: renderToStaticMarkup(<Footer />),
};

describe('internal links', () => {
  for (const [name, html] of Object.entries(pages)) {
    it(`${name}: every internal link resolves or is listed as pending`, () => {
      // next/link drops a trailing slash in static markup; the export adds it back (trailingSlash), so normalise it here.
      const hrefs = [...html.matchAll(/\shref="(\/[^"]*)"/g)].map((m) => {
        const path = (m[1] ?? '').split('#')[0] ?? '';
        return path.endsWith('/') ? path : `${path}/`;
      });
      for (const h of hrefs) expect(isKnownRoute(h), `${name} links to ${h}`).toBe(true);
    });
  }
  it('finds links on at least the download page and the footer', () => {
    expect(pages.download).toMatch(/href="\//);
    expect(pages.footer).toMatch(/href="\/docs/);
  });
  it('lists pending routes with a reason and a trailing slash', () => {
    for (const p of PENDING_ROUTES) {
      expect(p.prefix).toMatch(/^\/[a-z0-9-]+\/$/);
      expect(p.reason.length).toBeGreaterThan(5);
    }
  });
});
