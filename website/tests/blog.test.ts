import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { loadBlog, blogPosts } from '@site/blog-content.ts';
import { BLOG_ENABLED } from '@site/flags.ts';
import { FOOTER_NAV, PAGES, PRIMARY_NAV } from '@site/nav.ts';
import { pageMetadata } from '@site/seo.ts';
import { atomFeed } from '@site/feed.ts';
import { repoRoot } from '@site/repo.ts';

const GOOD_DESC = 'A description that is long enough to satisfy the fifty character minimum.';
function post(over: Record<string, unknown> = {}, name = '2026-01-02-example.md'): { root: string; repo: string } {
  const repo = mkdtempSync(join(tmpdir(), 'seyal-blog-'));
  writeFileSync(join(repo, 'README.md'), 'x');
  const root = join(repo, 'posts');
  mkdirSync(root);
  const fm = { title: 'T', description: GOOD_DESC, date: '2026-01-02', author: 'A', checked_at: 'abc1234', tags: ['engineering'], sources: ['README.md'], draft: false, ...over };
  const yaml = Object.entries(fm).map(([k, v]) => `${k}: ${JSON.stringify(v)}`).join('\n');
  writeFileSync(join(root, name), `---\n${yaml}\n---\n\nBody\n`);
  return { root, repo };
}

describe('blog rules', () => {
  it('loads a valid post, the slug from the file name', () => {
    const { root, repo } = post();
    expect(loadBlog(root, { repo })).toMatchObject([{ slug: 'example', date: '2026-01-02', body: 'Body' }]);
  });
  it.each([
    ['an unknown tag', { tags: ['gossip'] }, /tags/],
    ['no tags', { tags: [] }, /tags/],
    ['an unknown key', { featured: true }, /featured/],
    ['a bad date', { date: '2026-13-40' }, /date/],
    ['a short description', { description: 'short' }, /description/],
    ['a source that does not exist', { sources: ['docs/nope.md'] }, /does not exist/],
    ['a source that climbs out of the repository', { sources: ['../x'] }, /sources/],
    ['a date that differs from the file name', { date: '2026-01-03' }, /file name/],
    ['updated before date', { updated: '2026-01-01' }, /updated/],
    ['a checked_at that is not a commit hash', { checked_at: 'main' }, /checked_at/],
    ['a missing draft flag', { draft: undefined }, /draft/],
  ])('rejects %s', (_l, over, message) => {
    const { root, repo } = post(over);
    expect(() => loadBlog(root, { repo })).toThrow(message);
  });
  it('rejects a file name without a date', () => {
    const { root, repo } = post({}, 'example.md');
    expect(() => loadBlog(root, { repo })).toThrow(/YYYY-MM-DD-slug/);
  });
  it('keeps drafts out unless asked, so they cannot reach pages or feeds', () => {
    const { root, repo } = post({ draft: true });
    expect(loadBlog(root, { repo })).toEqual([]);
    expect(loadBlog(root, { repo, drafts: true })).toHaveLength(1);
  });
});

describe.skipIf(!BLOG_ENABLED)('the real blog', () => {
  it('has the first post with every source present', () => {
    const posts = blogPosts();
    const first = posts.find((p) => p.slug === 'why-the-window-is-only-a-client');
    expect(first?.sources).toEqual(['docs/service.md', 'docs/recovery.md', 'docs/adr/0004-live-handoff.md', 'website/src/content/docs/help/updates.md']);
    expect(() => loadBlog(undefined, { repo: repoRoot() })).not.toThrow();
  });
});

describe.skipIf(!BLOG_ENABLED)('the first post is pinned to a real commit', () => {
  const post = blogPosts().find((p) => p.slug === 'why-the-window-is-only-a-client');
  const git = (...args: string[]) => execFileSync('git', args, { cwd: repoRoot(), stdio: 'ignore' });
  const hasHistory = (() => {
    try {
      git('cat-file', '-e', `${post?.checked_at ?? 'HEAD'}^{commit}`);
      return true;
    } catch {
      return false; // shallow checkout without that commit: skip, do not fail
    }
  })();
  it.skipIf(!hasHistory)('has checked_at as a commit that contains every source', () => {
    for (const s of post?.sources ?? []) expect(() => git('cat-file', '-e', `${post?.checked_at}:${s}`), s).not.toThrow();
  });
});

describe.skipIf(!BLOG_ENABLED)('Atom feed', () => {
  const posts = blogPosts();
  const xml = atomFeed({ siteUrl: 'https://example.org', basePath: '/seyal', posts });
  it('is well-formed Atom with the required elements', () => {
    const doc = new DOMParser().parseFromString(xml, 'application/xml');
    expect(doc.querySelector('parsererror')).toBeNull();
    const feed = doc.documentElement;
    expect(feed.namespaceURI).toBe('http://www.w3.org/2005/Atom');
    for (const tag of ['title', 'id', 'updated']) expect(feed.getElementsByTagName(tag).length).toBeGreaterThan(0);
    const entry = [...doc.getElementsByTagName('entry')].find((e) => e.textContent?.includes('why-the-window-is-only-a-client'));
    for (const tag of ['title', 'id', 'updated', 'author', 'link']) expect(entry?.getElementsByTagName(tag).length).toBeGreaterThan(0);
    expect(entry?.getElementsByTagName('id')[0]?.textContent).toBe('https://example.org/seyal/blog/why-the-window-is-only-a-client/');
    expect(doc.querySelector('link[rel="self"]')?.getAttribute('href')).toBe('https://example.org/seyal/blog/feed.xml');
  });
  it('escapes markup and lists no draft', () => {
    const odd = atomFeed({ siteUrl: 'https://e.org', basePath: '', posts: [{ ...posts[0]!, title: 'A & <b>' }] });
    expect(odd).toContain('A &amp; &lt;b&gt;');
    expect(xml).not.toMatch(/draft/i);
  });
});

// The blog is on by default (site/flags.ts). This runs in both states; the blog tests above are skipped with BLOG_ENABLED=0.
describe('BLOG_ENABLED switch', () => {
  it('shows no post, no Blog link and no feed alternate when off, and all of them when on', () => {
    const labels = [...PRIMARY_NAV, ...FOOTER_NAV].map((l) => l.label);
    const m = pageMetadata({ route: '/docs/x/', title: 'x', description: 'a'.repeat(60) }, { siteUrl: 'https://example.org', basePath: '' });
    if (BLOG_ENABLED) {
      expect(blogPosts().length).toBeGreaterThan(0);
      expect(labels).toContain('Blog');
      expect(PAGES.some((p) => p.href === '/blog/')).toBe(true);
      expect(m.alternates?.types).toHaveProperty('application/atom+xml');
    } else {
      expect(blogPosts()).toEqual([]);
      expect(labels).not.toContain('Blog');
      expect(PAGES.some((p) => p.href.startsWith('/blog'))).toBe(false);
      expect(m.alternates?.types).not.toHaveProperty('application/atom+xml');
    }
  });
});
