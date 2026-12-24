import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { docsPages, loadDocs } from '@site/docs-content.ts';
import { DOCS_HOME, DOCS_ORDER, DOCS_SIDEBAR, docsPath, neighbours, rawPath } from '@site/docs-nav.ts';
import { LEGACY_DOCS_REDIRECTS } from '@site/legacy-redirects.ts';
import { REDIRECTS } from '@site/policy.ts';

function fixture(files: Record<string, string>): string {
  const root = mkdtempSync(join(tmpdir(), 'seyal-docs-'));
  for (const [name, text] of Object.entries(files)) {
    mkdirSync(dirname(join(root, name)), { recursive: true });
    writeFileSync(join(root, name), text);
  }
  return root;
}
const fm = (title: string, description: string, extra = '') => `---\ntitle: ${title}\ndescription: ${description}\n${extra}---\n\nBody.\n`;
const GOOD = 'A description that is long enough to satisfy the fifty character minimum.';

describe('docs loader', () => {
  it('reads every docs file, with the docs home as the empty slug', () => {
    const pages = docsPages();
    expect(pages.length).toBeGreaterThan(39);
    expect(pages.find((p) => p.slug === DOCS_HOME)?.title).toBe('Seyal documentation');
    expect(pages.find((p) => p.slug === 'agents/agent-guide')?.source).toBe('website/src/content/docs/agents/agent-guide.md');
  });

  it('accepts a valid page and returns the body as written', () => {
    const [page] = loadDocs(fixture({ 'a.md': fm('Title', GOOD) }));
    expect(page).toMatchObject({ slug: 'a', title: 'Title', body: 'Body.' });
  });

  it.each([
    ['an unknown key', fm('T', GOOD, 'sidebar: x\n'), /sidebar/],
    ['a description under 50 characters', fm('T', 'too short'), /description/],
    ['a description over 170 characters', fm('T', 'x'.repeat(171)), /description/],
    ['a title over 70 characters', fm('x'.repeat(71), GOOD), /title/],
    ['an empty title', fm('""', GOOD), /title/],
    ['no frontmatter', 'just text\n', /frontmatter/],
  ])('rejects %s', (_label, text, message) => {
    expect(() => loadDocs(fixture({ 'a.md': text }))).toThrow(message);
  });
});

describe('docs sidebar (site/docs-nav.ts)', () => {
  const onDisk = docsPages().map((p) => p.slug).sort();
  const inNav = DOCS_SIDEBAR.flatMap((g) => g.items);

  it('lists every docs file (a missing entry fails here)', () => {
    expect(onDisk.filter((s) => s !== DOCS_HOME && !inNav.includes(s))).toEqual([]);
  });
  it('has no entry without a file (an extra entry fails here)', () => {
    expect(inNav.filter((s) => !onDisk.includes(s))).toEqual([]);
  });
  it('lists nothing twice and keeps the Starlight groups in order (labels and items)', () => {
    expect(new Set(inNav).size).toBe(inNav.length);
    expect(DOCS_SIDEBAR.map((g) => g.label)).toEqual(['Start here', 'Use Seyal', 'Agents', 'Configure', 'Reference', 'Build for Seyal', 'Help']);
  });
  it('has one Start here group and no second list of the same pages in the sidebar', () => {
    expect(DOCS_SIDEBAR.filter((g) => /^start/i.test(g.label))).toHaveLength(1);
  });
  it('derives paths, twins and previous/next from one order', () => {
    expect(docsPath(DOCS_HOME)).toBe('/docs/');
    expect(docsPath('start/install')).toBe('/docs/start/install/');
    expect(rawPath(DOCS_HOME)).toBe('/raw/index.md');
    expect(rawPath('agents/agent-guide')).toBe('/raw/agents/agent-guide.md');
    expect(neighbours(DOCS_HOME)).toEqual({ prev: undefined, next: 'start/overview' });
    expect(neighbours(DOCS_ORDER[DOCS_ORDER.length - 1] ?? '').next).toBeUndefined();
    expect(neighbours('start/install')).toEqual({ prev: 'start/overview', next: 'start/quick-start' });
  });
});

describe('legacy redirects', () => {
  it('has one 301 for every docs page except the old home (which is the marketing home now)', () => {
    const expected = docsPages().filter((p) => p.slug !== DOCS_HOME).map((p) => `/${p.slug}/`).sort();
    expect(LEGACY_DOCS_REDIRECTS.map((r) => r.from).sort()).toEqual(expected);
    expect(LEGACY_DOCS_REDIRECTS.length).toBe(41);
    for (const r of LEGACY_DOCS_REDIRECTS) {
      expect(r.to).toBe(`/docs${r.from}`);
      expect(r.status).toBe(301);
    }
  });
  it('flows into the policy that every host emitter reads', () => {
    for (const r of LEGACY_DOCS_REDIRECTS) expect(REDIRECTS).toContainEqual(r);
  });
});
