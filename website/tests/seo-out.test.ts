// @vitest-environment node
import { cpSync, existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
// @ts-expect-error plain .mjs without types
import { checkSeo, envOfBuild } from '../scripts/seo-checks.mjs';
// @ts-expect-error plain .mjs without types
import { lintDir } from '../scripts/truth-lint.mjs';
import { makeSite, type FixtureEnv } from './seo-fixture';

// The rules are proven on a synthetic tree built here (no Next build, no environment variables), at the root and under a base
// path, by breaking one thing at a time. A finished build in out/ is checked too when one exists.
const NOW = new Date();
const check = (dir: string, env: FixtureEnv): string[] => checkSeo(dir, env, { publicRelease: false, now: NOW });
const edit = (dir: string, file: string, f: (s: string) => string) => writeFileSync(join(dir, file), f(readFileSync(join(dir, file), 'utf8')));

describe.each<FixtureEnv>([
  { siteUrl: 'https://example.org', basePath: '' },
  { siteUrl: 'https://example.org', basePath: '/seyal' },
])('SEO rules on a synthetic site (base path "$basePath")', { timeout: 60_000 }, (env) => {
  const fresh = (): string => makeSite(env, NOW);
  const broken = (fn: (dir: string) => void): string => {
    const dir = fresh();
    fn(dir);
    return check(dir, env).join('\n');
  };

  it('a correct site has no problems and its environment is read from the build', () => {
    const dir = fresh();
    expect(check(dir, env)).toEqual([]);
    expect(envOfBuild(dir)).toEqual(env);
  });

  it('reports a wrong canonical, noindex, a duplicate title and a missing og:image', () => {
    const p = broken((d) => {
      edit(d, 'faq/index.html', (s) => s.replace(/<link rel="canonical" href="[^"]*"/, '<link rel="canonical" href="https://elsewhere.test/"'));
      edit(d, 'about/index.html', (s) => s.replace('<meta name="robots" content="index, follow"/>', '<meta name="robots" content="noindex"/>'));
      edit(d, 'features/index.html', (s) => s.replace(/<title>[^<]*<\/title>/, `<title>${/<title>([^<]*)<\/title>/.exec(readFileSync(join(d, 'security/index.html'), 'utf8'))?.[1]}</title>`));
      edit(d, 'security/index.html', (s) => s.replace(/<meta property="og:image" content="[^"]*"\/>/, ''));
    });
    expect(p).toMatch(/faq\/: canonical is/);
    expect(p).toMatch(/about\/: indexable page marked noindex/);
    expect(p).toMatch(/title duplicates/);
    expect(p).toMatch(/security\/: og:image missing/);
  });

  it('reports forbidden JSON-LD, a FAQ answer that differs from the page, a skipped heading and an image without alt', () => {
    const p = broken((d) => {
      edit(d, 'download/index.html', (s) => s.replace('"@graph":[', '"@graph":[{"@type":"SoftwareApplication","name":"x","applicationCategory":"A","operatingSystem":"macOS","offers":{"price":0}},'));
      edit(d, 'faq/index.html', (s) => s.replace('A native terminal for Apple Silicon Macs for everyday command-line work.', 'Something else entirely.'));
      edit(d, 'about/index.html', (s) => s.replace('</h1>', '</h1><h4>x</h4>'));
      edit(d, 'features/index.html', (s) => s.replace('</body>', '<img src="/x.png"/></body>'));
    });
    expect(p).toMatch(/download\/: JSON-LD .*offers must not be published/);
    expect(p).toMatch(/FAQPage answer is not in the visible text/);
    expect(p).toMatch(/about\/: .*heading level jumps/);
    expect(p).toMatch(/features\/: <img> without alt/);
  });

  it('reports sitemap, robots, llms, security.txt and twin breakage', () => {
    const p = broken((d) => {
      edit(d, 'sitemap.xml', (s) => s.replace('</urlset>', `<url><loc>${env.siteUrl}${env.basePath}/404.html</loc></url></urlset>`));
      edit(d, 'robots.txt', (s) => s.replace(/User-agent: GPTBot\nAllow: \//, 'User-agent: GPTBot\nDisallow: /'));
      edit(d, 'llms.txt', (s) => s.replace('# Seyal\n', '# Other\n').replace(/\/raw\/start\/install\.md/, '/raw/start/gone.md'));
      edit(d, '.well-known/security.txt', (s) => s.replace(/Expires: .*/, 'Expires: 2020-01-01T00:00:00Z'));
      edit(d, 'raw/faq.md', (s) => `${s}\n<div>html</div>\n`);
    });
    expect(p).toMatch(/sitemap\.xml: .*404\.html is not an indexable page/);
    expect(p).toMatch(/GPTBot is blocked/);
    expect(p).toMatch(/llms\.txt: first line/);
    expect(p).toMatch(/llms\.txt: link does not resolve/);
    expect(p).toMatch(/Expires must be in the future/);
    expect(p).toMatch(/raw\/faq\.md: HTML in a Markdown twin/);
  });
});

const out = join(process.cwd(), 'out');
// Not hermetic by nature (it reads whatever build is in out/, which may be stale or built for another origin or base path),
// so it only runs when asked: CHECK_BUILD_OUTPUT=1. `npm run check-seo` and `npm run truth-lint` check the real build in CI.
describe.skipIf(process.env.CHECK_BUILD_OUTPUT !== '1' || !existsSync(join(out, 'sitemap.xml')))('a finished build in out/', { timeout: 120_000 }, () => {
  it('passes the same rules with the origin and base path it was built for, and the truth lint', () => {
    expect(check(out, envOfBuild(out))).toEqual([]);
    const r = lintDir(out);
    expect(r.problems).toEqual([]);
    expect(r.pages).toBeGreaterThan(100);
  });
  it('copy of it: a broken canonical is reported', () => {
    const dir = mkdtempSync(join(tmpdir(), 'seo-out-'));
    cpSync(out, dir, { recursive: true, filter: (s) => !/\/(pagefind|_next|images)(\/|$)/.test(s) });
    edit(dir, 'faq/index.html', (s) => s.replace(/<link rel="canonical" href="[^"]*"/, '<link rel="canonical" href="https://elsewhere.test/"'));
    expect(check(dir, envOfBuild(out)).join()).toMatch(/faq\/: canonical is/);
  });
});
