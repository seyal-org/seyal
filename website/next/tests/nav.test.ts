import { BLOG_ENABLED } from '@site/flags.ts';
import { describe, expect, it } from 'vitest';
import { FOOTER_NAV, PAGES, PRIMARY_NAV, isCurrent } from '@site/nav.ts';

describe('nav registry', () => {
  it('uses unique internal hrefs that start and end with a slash', () => {
    const hrefs = PAGES.map((p) => p.href);
    expect(new Set(hrefs).size).toBe(hrefs.length);
    for (const h of hrefs) expect(h).toMatch(/^\/([a-z0-9-]+\/)*$/);
  });

  it('lists every primary link as a page', () => {
    const hrefs = new Set(PAGES.map((p) => p.href));
    for (const l of PRIMARY_NAV) expect(hrefs.has(l.href)).toBe(true);
  });

  it('keeps the footer links and order from the content plan', () => {
    expect(FOOTER_NAV.map((l) => l.label)).toEqual([
      'Docs',
      'Release status',
      ...(BLOG_ENABLED ? ['Blog'] : []),
      'Security',
      'Privacy',
      'Changelog',
      'FAQ',
      'About',
      'For agents',
      'GitHub',
      'License (Apache-2.0)',
    ]);
    for (const l of FOOTER_NAV) {
      if (l.external) expect(l.href).toMatch(/^https:\/\//);
      else expect(PAGES.some((p) => p.href === l.href)).toBe(true);
    }
  });

  it('features at least one page and marks the current section', () => {
    expect(PAGES.some((p) => p.featured)).toBe(true);
    expect(isCurrent('/docs/start/', '/docs/')).toBe(true);
    expect(isCurrent('/docs/', '/features/')).toBe(false);
    expect(isCurrent('/features/', '/')).toBe(false);
    expect(isCurrent('/', '/')).toBe(true);
  });
});
