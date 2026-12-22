import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import AboutPage from '@/app/about/page';
import FaqPage from '@/app/faq/page';
import SecurityPage from '@/app/security/page';
import { ChangelogBody } from '@/components/info/ChangelogBody';
import { DownloadBody } from '@/components/info/DownloadBody';
import { Footer } from '@/components/chrome/Footer';
import { PENDING_ROUTES } from '@site/pending-routes.ts';
import type { Release } from '@site/releases-schema.ts';

const r = (tag: string, state: Release['state']): Release => ({ tag, date: '2026-12-30', commit: 'abc123456', state });
const none = [r('v2026.12.22', 'draft')];
const beta = [r('v2027.01.05', 'beta')];
const stable = [r('v2027.02.01', 'stable'), r('v2027.01.05', 'beta')];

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

const appDir = join(process.cwd(), 'src', 'app');
const exists = (route: string) => route === '/' ? existsSync(join(appDir, 'page.tsx')) : existsSync(join(appDir, ...route.split('/').filter(Boolean), 'page.tsx'));

describe('internal links', () => {
  for (const [name, html] of Object.entries(pages)) {
    it(`${name}: every internal link resolves or is listed as pending`, () => {
      // next/link drops a trailing slash in static markup; the export adds it back (trailingSlash), so normalise it here.
      const hrefs = [...html.matchAll(/\shref="(\/[^"]*)"/g)].map((m) => {
        const path = (m[1] ?? '').split('#')[0] ?? '';
        return path.endsWith('/') ? path : `${path}/`;
      });
      for (const h of hrefs) {
        const ok = exists(h) || PENDING_ROUTES.some((p) => h.startsWith(p.prefix));
        expect(ok, `${name} links to ${h}`).toBe(true);
      }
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
