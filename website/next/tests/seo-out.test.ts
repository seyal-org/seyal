// @vitest-environment node
import { cpSync, existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
// @ts-expect-error plain .mjs without types
import { checkSeo } from '../scripts/seo-checks.mjs';
// @ts-expect-error plain .mjs without types
import { lintDir } from '../scripts/truth-lint.mjs';
import { parseEnv } from '../src/lib/env';

// Runs over a finished build (`npm run build`); skipped before one exists. The mutation cases copy it and break one thing each.
const out = join(process.cwd(), 'out');
const built = existsSync(join(out, 'index.html')) && existsSync(join(out, 'sitemap.xml'));
const env = parseEnv(process.env, true);
const check = (dir: string): string[] => checkSeo(dir, env, { publicRelease: false });

describe.skipIf(!built)('built site: SEO and agent surface', { timeout: 120_000 }, () => {
  it('has no problems', () => {
    expect(check(out)).toEqual([]);
  });
  it('truth lint covers the generated artifacts, metadata and JSON-LD', () => {
    const r = lintDir(out);
    expect(r.problems).toEqual([]);
    expect(r.pages).toBeGreaterThan(100);
  });

  const mutate = (fn: (dir: string) => void): string[] => {
    const dir = mkdtempSync(join(tmpdir(), 'seo-out-'));
    cpSync(out, dir, { recursive: true, filter: (s) => !/\/(pagefind|_next|images)(\/|$)/.test(s) });
    fn(dir);
    return check(dir);
  };
  const edit = (dir: string, file: string, f: (s: string) => string) => writeFileSync(join(dir, file), f(readFileSync(join(dir, file), 'utf8')));

  it('reports a wrong canonical, noindex, a duplicate title and a missing og:image', () => {
    const p = mutate((d) => {
      edit(d, 'faq/index.html', (s) => s.replace(/<link rel="canonical" href="[^"]*"/, '<link rel="canonical" href="https://elsewhere.test/"'));
      edit(d, 'about/index.html', (s) => s.replace('<meta name="robots" content="index, follow"/>', '<meta name="robots" content="noindex"/>'));
      edit(d, 'features/index.html', (s) => s.replace(/<title>[^<]*<\/title>/, '<title>FAQ | Seyal</title>'));
      edit(d, 'security/index.html', (s) => s.replace(/<meta property="og:image" content="[^"]*"\/>/, ''));
    }).join('\n');
    expect(p).toMatch(/faq\/: canonical is/);
    expect(p).toMatch(/about\/: indexable page marked noindex/);
    expect(p).toMatch(/title duplicates/);
    expect(p).toMatch(/security\/: og:image missing/);
  });
  it('reports forbidden JSON-LD and a FAQ answer that differs from the page', () => {
    const p = mutate((d) => {
      edit(d, 'download/index.html', (s) => s.replace('"applicationCategory"', '"offers":{"price":0},"applicationCategory"'));
      edit(d, 'faq/index.html', (s) => s.replace(/"text":"A native terminal/, '"text":"Something else'));
    }).join('\n');
    expect(p).toMatch(/download\/: JSON-LD .*offers must not be published/);
    expect(p).toMatch(/FAQPage answer is not in the visible text/);
  });
  it('reports sitemap, robots, llms and security.txt breakage', () => {
    const p = mutate((d) => {
      edit(d, 'sitemap.xml', (s) => s.replace('</urlset>', '<url><loc>https://example.org/404.html</loc></url></urlset>'));
      edit(d, 'robots.txt', (s) => s.replace(/User-agent: GPTBot\nAllow: \//, 'User-agent: GPTBot\nDisallow: /'));
      edit(d, 'llms.txt', (s) => s.replace('# Seyal\n', '# Other\n').replace(/\/raw\/start\/install\.md/, '/raw/start/gone.md'));
      edit(d, '.well-known/security.txt', (s) => s.replace(/Expires: .*/, 'Expires: 2020-01-01T00:00:00Z'));
      edit(d, 'raw/faq.md', (s) => `${s}\n<div>html</div>\n`);
    }).join('\n');
    expect(p).toMatch(/sitemap\.xml: .*404\.html is not an indexable page/);
    expect(p).toMatch(/GPTBot is blocked/);
    expect(p).toMatch(/llms\.txt: first line/);
    expect(p).toMatch(/llms\.txt: link does not resolve/);
    expect(p).toMatch(/Expires must be in the future/);
    expect(p).toMatch(/raw\/faq\.md: HTML in a Markdown twin/);
  });
});
