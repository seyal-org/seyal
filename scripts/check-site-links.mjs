// Check a built Starlight site: every local href/src resolves to a file, every #fragment resolves to
// an id in its target page, and every page has a title, one h1 and an html lang. External links are
// listed (not fetched) so a reviewer or a separate job can check them.
// With --base /seyal every root-relative link must carry that prefix (the site is served under it) and is
// then resolved from the build directory without it.
// Usage: node scripts/check-site-links.mjs website/dist [--base /seyal] [--external] [--lockfile website/package-lock.json]
//        node scripts/check-site-links.mjs --self-test
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { prefixBase } from '../website/src/plugins/base-links.mjs';

const walk = (dir) => readdirSync(dir).flatMap((name) => {
  const path = join(dir, name);
  return statSync(path).isDirectory() ? walk(path) : [path];
});

function checkSite(root, base = '') {
  const pages = walk(root).filter((f) => f.endsWith('.html'));
  const problems = [];
  const external = new Set();
  const ids = new Map();
  if (pages.length === 0) problems.push('no HTML pages found: the build is empty or the path is wrong');
  const idsOf = (file) => {
    if (!ids.has(file)) ids.set(file, new Set([...readFileSync(file, 'utf8').matchAll(/\bid="([^"]+)"/g)].map((m) => m[1])));
    return ids.get(file);
  };
  for (const page of pages) {
    const html = readFileSync(page, 'utf8');
    const name = page.slice(root.length);
    if (!/<html[^>]*\blang="[^"]+"/.test(html)) problems.push(`${name}: missing html lang`);
    if (!/<title>[^<]+<\/title>/.test(html)) problems.push(`${name}: missing title`);
    if ((html.match(/<h1\b/g) || []).length !== 1) problems.push(`${name}: expected exactly one h1`);
    for (const image of html.matchAll(/<img\b[^>]*>/g)) {
      if (!/\balt="/.test(image[0])) problems.push(`${name}: image without alt text`);
    }
    for (const m of html.matchAll(/(?:href|src)="([^"]+)"/g)) {
      const url = m[1];
      if (/^(https?:)?\/\//.test(url)) { external.add(url); continue; }
      if (/^(mailto:|data:|javascript:)/.test(url)) continue;
      const [path, hash] = url.split('#');
      let clean = decodeURIComponent(path.split('?')[0]);
      if (base && clean.startsWith('/')) {
        if (clean !== base && !clean.startsWith(`${base}/`)) { problems.push(`${name}: link without the ${base} base path ${url}`); continue; }
        clean = clean.slice(base.length) || '/';
      }
      // Absolute paths resolve from the site root; relative ones from the page's own folder.
      let target = clean === '' ? page : clean.startsWith('/') ? join(root, clean) : join(dirname(page), clean);
      if (clean.endsWith('/')) target = join(target, 'index.html');
      if (!existsSync(target)) { problems.push(`${name}: broken ${url}`); continue; }
      if (hash && target.endsWith('.html') && !idsOf(target).has(decodeURIComponent(hash))) problems.push(`${name}: missing anchor ${url}`);
    }
  }
  return { pages: pages.length, problems, external };
}

function checkLockfile(file) {
  const problems = [];
  const lock = JSON.parse(readFileSync(file, 'utf8'));
  for (const [name, entry] of Object.entries(lock.packages || {})) {
    if (name === '' || entry.link) continue;
    if (!entry.integrity || !entry.resolved) problems.push(`${file}: ${name} has no resolved URL and integrity hash`);
    else if (!entry.resolved.startsWith('https://registry.npmjs.org/')) problems.push(`${file}: ${name} resolves outside the npm registry`);
  }
  return problems;
}

function selfTest() {
  const dir = mkdtempSync(join(tmpdir(), 'site-links-'));
  let failed = 0;
  const expect = (label, ok) => { console.log(`${ok ? 'PASS' : 'FAIL'}  self-test: ${label}`); failed += ok ? 0 : 1; };
  try {
    const page = (body, title = 'T') => `<html lang="en"><head><title>${title}</title></head><body><h1>x</h1>${body}</body></html>`;
    const write = (name, html) => { mkdirSync(dirname(join(dir, name)), { recursive: true }); writeFileSync(join(dir, name), html); };
    write('index.html', page('<a href="/a/">a</a><a href="a/#sec">rel</a><img src="/i.png" alt="i">'));
    write('a/index.html', page('<h2 id="sec">s</h2><a href="../">up</a>'));
    write('i.png', 'x');
    expect('a good site passes', checkSite(dir).problems.length === 0);
    write('bad/index.html', page('<a href="/nope/">x</a><a href="/a/#missing">y</a><img src="/i.png">'));
    const bad = checkSite(dir).problems.join('\n');
    expect('a broken link is reported', /broken \/nope\//.test(bad));
    expect('a missing anchor is reported', /missing anchor/.test(bad));
    expect('an image without alt text is reported', /without alt/.test(bad));
    const empty = mkdtempSync(join(tmpdir(), 'site-empty-'));
    expect('an empty build is reported', checkSite(empty).problems.length > 0);
    rmSync(empty, { recursive: true });
    writeFileSync(join(dir, 'lock.json'), JSON.stringify({ packages: { '': {}, 'node_modules/x': { version: '1' } } }));
    expect('a lockfile entry without integrity is reported', checkLockfile(join(dir, 'lock.json')).length === 1);
    expect('root-relative links get the base path', prefixBase('<a href="/a/">x</a><img src="/i.png">', '/seyal') === '<a href="/seyal/a/">x</a><img src="/seyal/i.png">');
    expect('prefixed, protocol-relative and external links are left alone', prefixBase('<a href="/seyal/a/">x</a><a href="//cdn/x">y</a><a href="https://e.org/">z</a>', '/seyal') === '<a href="/seyal/a/">x</a><a href="//cdn/x">y</a><a href="https://e.org/">z</a>');
    const siteDir = mkdtempSync(join(tmpdir(), 'site-base-'));
    mkdirSync(join(siteDir, 'a'), { recursive: true });
    writeFileSync(join(siteDir, 'index.html'), page('<a href="/seyal/a/">ok</a>'));
    writeFileSync(join(siteDir, 'a/index.html'), page('<a href="/a/">bad</a>'));
    const based = checkSite(siteDir, '/seyal');
    expect('a link without the base path is reported', based.problems.length === 1 && /without the \/seyal base path/.test(based.problems[0]));
    rmSync(siteDir, { recursive: true });
    writeFileSync(join(dir, 'lock2.json'), JSON.stringify({ packages: { 'node_modules/x': { resolved: 'https://example.invalid/x.tgz', integrity: 'sha512-x' } } }));
    expect('a lockfile entry outside the npm registry is reported', checkLockfile(join(dir, 'lock2.json')).length === 1);
  } finally { rmSync(dir, { recursive: true, force: true }); }
  process.exit(failed ? 1 : 0);
}

const args = process.argv.slice(2);
if (args.includes('--self-test')) selfTest();
const lockIndex = args.indexOf('--lockfile');
const baseIndex = args.indexOf('--base');
const root = args.find((a, i) => !a.startsWith('--') && !(lockIndex >= 0 && i === lockIndex + 1) && !(baseIndex >= 0 && i === baseIndex + 1));
if (!root || !existsSync(root)) {
  console.error('usage: node scripts/check-site-links.mjs <built site directory> [--external] [--lockfile FILE] | --self-test');
  process.exit(2);
}
const { pages, problems, external } = checkSite(root, baseIndex >= 0 ? args[baseIndex + 1] : '');
if (lockIndex >= 0) problems.push(...checkLockfile(args[lockIndex + 1]));
console.log(`${pages} pages, ${problems.length} problems`);
for (const p of problems) console.log(`  ${p}`);
if (args.includes('--external')) console.log([...external].sort().join('\n'));
process.exit(problems.length ? 1 : 0);
