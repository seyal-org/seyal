import { existsSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { docsPages } from '@site/docs-content.ts';
import { renderMarkdown, rewriteHref, type RenderOptions } from '@site/markdown.ts';
import { rawTwin } from '@site/raw-twin.ts';
import { publicDir } from '@site/repo.ts';

const slugs = new Set(docsPages().map((p) => p.slug));
const opts = (over: Partial<RenderOptions> = {}): RenderOptions => ({ basePath: '', docsSlugs: slugs, strictLinks: true, ...over });
const html = async (md: string, over?: Partial<RenderOptions>) => (await renderMarkdown(md, opts(over))).html;

describe('asides', () => {
  it('turns :::caution[Title] into a labelled note aside with a title and a body', async () => {
    const out = await html(':::caution[Early release]\nText with `code`.\n:::\n');
    expect(out).toContain('<aside class="callout callout-caution" role="note" aria-label="Early release">');
    expect(out).toContain('<p class="callout-title" aria-hidden="true">Early release</p>');
    expect(out).toContain('<div class="callout-body">\n<p>Text with <code>code</code>.</p>\n</div></aside>');
  });
  it('uses the kind as the title when there is no label', async () => {
    expect(await html(':::note\nx\n:::\n')).toContain('aria-label="Note"');
  });
  it('rejects an unknown container', async () => {
    await expect(html(':::sparkle\nx\n:::\n')).rejects.toThrow(/sparkle/);
  });
  it('gives back text that only looks like a directive', async () => {
    const out = await html('Press :ready at 10:30 or ::here now.\n');
    expect(out).toContain('Press :ready at 10:30 or ::here now.');
    expect(out).not.toContain('<ready');
  });
});

describe('links and images', () => {
  const o = { basePath: '/seyal', docsSlugs: slugs, strictLinks: true };
  it('moves root-relative docs links below /docs/ and adds the base path', () => {
    expect(rewriteHref('/terminal/session-state/', o)).toBe('/seyal/docs/terminal/session-state/');
    expect(rewriteHref('/terminal/layout/#move-a-running-terminal', o)).toBe('/seyal/docs/terminal/layout/#move-a-running-terminal');
    expect(rewriteHref('/', o)).toBe('/seyal/docs/');
    expect(rewriteHref('/terminal/session-state/', { ...o, basePath: '' })).toBe('/docs/terminal/session-state/');
  });
  it('adds only the base path to files, and leaves external, hash and relative links alone', () => {
    expect(rewriteHref('/images/a.png', o)).toBe('/seyal/images/a.png');
    expect(rewriteHref('/raw/index.md', { ...o, strictLinks: false })).toBe('/seyal/raw/index.md');
    for (const h of ['https://example.org/x/', '#top', 'mailto:a@b.c', '//cdn/x', '../x/']) expect(rewriteHref(h, o)).toBe(h);
  });
  it('fails on a docs-looking link that names no page', () => {
    expect(() => rewriteHref('/nope/page/', o)).toThrow(/names no docs page/);
    expect(rewriteHref('/nope/page/', { ...o, strictLinks: false })).toBe('/seyal/nope/page/');
  });
  it('rewrites links in rendered content and sizes images from their file', async () => {
    const out = await html('[s](/terminal/session-state/) ![a](/images/release-0-0-1-beta-6/workspace-and-changes.png)', { basePath: '/seyal', publicDir: publicDir() });
    expect(out).toContain('href="/seyal/docs/terminal/session-state/"');
    expect(out).toMatch(/src="\/seyal\/images\/release-0-0-1-beta-6\/workspace-and-changes\.png"/);
    expect(out).toMatch(/width="\d+" height="\d+"/);
    expect(out).toContain('loading="lazy"');
  });
  it('requires alt text', async () => {
    await expect(html('![](/images/x.png)').then(() => 'ok')).resolves.toBe('ok');
    await expect(html('<img src="/images/x.png">')).rejects.toThrow(/alt/);
  });
});

describe('structure', () => {
  it('slugs headings like Starlight (github-slugger), with collision suffixes', async () => {
    const r = await renderMarkdown('## Hello, World!\n\n## Hello, World!\n\n### `code` & more\n', opts());
    expect(r.headings.map((h) => h.id)).toEqual(['hello-world', 'hello-world-1', 'code--more']);
    expect(r.html).toMatch(/<a class="hanchor" aria-label="Link to this section" data-pagefind-ignore(="")? href="#hello-world"><\/a>/);
  });
  it('refuses an h1 in content', async () => {
    await expect(html('# Title\n')).rejects.toThrow(/h1/);
  });
  it('wraps tables in a focusable scroll region and code in a focusable pre without style attributes', async () => {
    const out = await html('| a | b |\n|---|---|\n| 1 | 2 |\n\n```sh\necho "x" # c\n```\n\n```json\n{"a": 1}\n```\n');
    expect(out).toContain('<div class="table-scroll" tabindex="0"><table>');
    expect(out).toContain('<pre class="code" tabindex="0" data-lang="sh">');
    expect(out).toContain('class="tk-comment"');
    expect(out).not.toMatch(/\sstyle=/);
  });
  it('rejects a style attribute in raw HTML', async () => {
    await expect(html('<div style="color:red">x</div>\n')).rejects.toThrow(/style/);
  });
  it('keeps the raw wrappers the docs use', async () => {
    expect(await html('<div class="docs-jump-grid">\n\n- [a](/agents/)\n\n</div>\n')).toContain('<div class="docs-jump-grid">');
  });
});

describe('every docs page', () => {
  it('renders, with no h1, no style attribute and ids that are unique', async () => {
    for (const p of docsPages()) {
      const r = await renderMarkdown(p.body, opts({ basePath: '/seyal', publicDir: publicDir() }));
      expect(r.html, p.slug).not.toMatch(/\sstyle=|<h1/);
      const ids = r.headings.map((h) => h.id);
      expect(new Set(ids).size, p.slug).toBe(ids.length);
    }
  }, 60000);
});

// One-off comparison with a Starlight build from before the cutover (build it from a commit before the cutover and set
// ASTRO_DIST to its dist directory). Skipped everywhere else: the Astro site is no longer in the repository.
const dist = resolve(process.env.ASTRO_DIST ?? join(process.cwd(), 'dist'));
describe.skipIf(!existsSync(join(dist, 'index.html')))('against the Starlight build', () => {
  const starlightHtml = (slug: string) => readFileSync(join(dist, slug, 'index.html'), 'utf8');
  const idsIn = (page: string) => {
    const main = /<div class="sl-markdown-content">([\s\S]*?)<\/div>\s*<\/div>\s*<\/main>|<div class="sl-markdown-content">([\s\S]*)/.exec(page);
    return [...(main?.[0] ?? '').matchAll(/<h([2-6])\b[^>]*\bid="([^"]+)"/g)].map((m) => m[2] ?? '');
  };

  it('gives every heading the id Starlight gave it', async () => {
    let checked = 0;
    for (const p of docsPages()) {
      const r = await renderMarkdown(p.body, opts());
      expect(r.headings.map((h) => h.id), p.slug).toEqual(idsIn(starlightHtml(p.slug)));
      checked += r.headings.length;
    }
    expect(checked).toBeGreaterThan(150);
  }, 60000);

  it.each(['/seyal', ''])('emits raw twins byte-equal to the Starlight twin (base %j)', (base) => {
    for (const p of docsPages()) {
      const reference = readFileSync(join(dist, 'raw', `${p.slug === '' ? 'index' : p.slug}.md`), 'utf8');
      // The reference was built with base /seyal; a different base differs only in that prefix.
      const expected = base === '/seyal' ? reference : reference.replace(/\]\(\/seyal\//g, '](/');
      expect(rawTwin(p, base), p.slug).toBe(expected);
    }
  });
});
