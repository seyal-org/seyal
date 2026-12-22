import { render } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import Home from '@/app/page';
import { PrefsProvider } from '@/components/chrome/PrefsProvider';
import { REPO_URL } from '@site/nav.ts';
import { PENDING_ROUTES, isKnownRoute } from '@site/pending-routes.ts';

describe('links on Home', () => {
  const home = () =>
    render(
      <PrefsProvider>
        <Home />
      </PrefsProvider>,
    ).container;
  // The exported site ends internal links with '/'; the test renderer does not add it.
  const slash = (h: string) => h.replace(/\/?(#.*)?$/, '/$1');
  const hrefsOf = (c: HTMLElement) => [...c.querySelectorAll('a[href]')].map((a) => a.getAttribute('href') ?? '');

  it('every internal link is a built route, a route a later slice builds (pending-routes.ts) or an anchor on this page', () => {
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

  it('the closing section links /download/ and /docs/, which are pending routes', () => {
    expect(PENDING_ROUTES.map((r) => r.prefix)).toEqual(expect.arrayContaining(['/docs/', '/download/', '/features/']));
    expect(hrefsOf(home()).map(slash)).toEqual(expect.arrayContaining(['/download/', '/docs/']));
  });

  it('a mistyped internal route is not known (failing fixture)', () => {
    expect(isKnownRoute('/dowload/')).toBe(false);
  });
});
