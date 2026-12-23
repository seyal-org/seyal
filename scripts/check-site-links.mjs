// Check a built site (the Next.js static export, website/out): every local href/src resolves to
// a file, every #fragment resolves to an id in its target page, and every page has a title, one h1 and an
// html lang; images carry alt text of at most 160 characters. Redirect stubs (meta refresh pages the legacy
// URLs become) are checked for a resolving target instead. External links are listed (not fetched) so a
// reviewer or a separate job can check them.
// With --base /seyal every root-relative link must carry that prefix (the site is served under it) and is
// then resolved from the build directory without it.
// Usage: node scripts/check-site-links.mjs website/out [--base /seyal] [--external] [--lockfile website/package-lock.json]
//        node scripts/check-site-links.mjs --dir website/out [--base ""] [--pending /features/,/download/]
//   --dir is the same as the positional path. --pending lists routes that later migration slices still have to
//   build: a link to exactly one of them is not reported (remove entries as the pages land).
//        node scripts/check-site-links.mjs --self-test
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';

// Prefixes every root-relative href and src that does not carry the base yet. Only the self-test uses it: it is the
// reference for what a base-path build must look like (the site now gets its base path from Next's basePath).
function prefixBase(html, base) {
  const prefix = base.replace(/\/+$/, '');
  if (!prefix) return html;
  return html.replace(/\b(href|src)="(\/(?!\/)[^"]*)"/g, (match, attr, value) =>
    value === prefix || value.startsWith(`${prefix}/`) ? match : `${attr}="${prefix}${value}"`,
  );
}

const walk = (dir) => readdirSync(dir).flatMap((name) => {
  const path = join(dir, name);
  return statSync(path).isDirectory() ? walk(path) : [path];
});

// Resolve one local URL found in `page`; returns the problems (none when it resolves).
function checkTarget(url, page, root, base, name, idsOf) {
  const [path, hash] = url.split('#');
  let clean = decodeURIComponent(path.split('?')[0]);
  if (base && clean.startsWith('/')) {
    if (clean !== base && !clean.startsWith(`${base}/`)) return [`${name}: link without the ${base} base path ${url}`];
    clean = clean.slice(base.length) || '/';
  }
  // Absolute paths resolve from the site root; relative ones from the page's own folder.
  let target = clean === '' ? page : clean.startsWith('/') ? join(root, clean) : join(dirname(page), clean);
  if (clean.endsWith('/')) target = join(target, 'index.html');
  if (!existsSync(target)) return [`${name}: broken ${url}`];
  if (hash && target.endsWith('.html') && !idsOf(target).has(decodeURIComponent(hash))) return [`${name}: missing anchor ${url}`];
  return [];
}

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
    const refresh = /<meta http-equiv="refresh" content="\d+;url=([^"]+)"/i.exec(html);
    if (refresh) {
      problems.push(...checkTarget(refresh[1], page, root, base, name, idsOf));
      continue;
    }
    if (!/<html[^>]*\blang="[^"]+"/.test(html)) problems.push(`${name}: missing html lang`);
    if (!/<title>[^<]+<\/title>/.test(html)) problems.push(`${name}: missing title`);
    if ((html.match(/<h1\b/g) || []).length !== 1) problems.push(`${name}: expected exactly one h1`);
    for (const image of html.matchAll(/<img\b[^>]*>/g)) {
      const alt = /\balt="([^"]*)"/.exec(image[0]);
      if (!alt) problems.push(`${name}: image without alt text`);
      else if ((alt[1] ?? '').length > 160) problems.push(`${name}: alt text over 160 characters`);
    }
    for (const m of html.matchAll(/(?:href|src)="([^"]+)"/g)) {
      const url = m[1];
      if (/^(https?:)?\/\//.test(url)) { external.add(url); continue; }
      if (/^(mailto:|data:|javascript:)/.test(url)) continue;
      problems.push(...checkTarget(url, page, root, base, name, idsOf));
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
    const stubs = mkdtempSync(join(tmpdir(), 'site-stub-'));
    const stub = (to) => `<!DOCTYPE html><html lang="en"><head><title>Moved</title><meta http-equiv="refresh" content="0;url=${to}"/></head><body><a href="${to}">moved</a></body></html>`;
    mkdirSync(join(stubs, 'old'), { recursive: true });
    mkdirSync(join(stubs, 'docs/new'), { recursive: true });
    writeFileSync(join(stubs, 'index.html'), page('<a href="/seyal/docs/new/">ok</a>'));
    writeFileSync(join(stubs, 'docs/new/index.html'), page('x'));
    writeFileSync(join(stubs, 'old/index.html'), stub('/seyal/docs/new/'));
    expect('a redirect stub with a resolving target passes without an h1', checkSite(stubs, '/seyal').problems.length === 0);
    writeFileSync(join(stubs, 'old/index.html'), stub('/seyal/docs/gone/'));
    expect('a redirect stub whose target is missing is reported', /broken \/seyal\/docs\/gone\//.test(checkSite(stubs, '/seyal').problems.join('\n')));
    rmSync(stubs, { recursive: true });
    write('long/index.html', page(`<img src="/i.png" alt="${'x'.repeat(161)}">`));
    expect('alt text over 160 characters is reported', /alt text over 160/.test(checkSite(dir).problems.join('\n')));
    writeFileSync(join(dir, 'lock2.json'), JSON.stringify({ packages: { 'node_modules/x': { resolved: 'https://example.invalid/x.tgz', integrity: 'sha512-x' } } }));
    expect('a lockfile entry outside the npm registry is reported', checkLockfile(join(dir, 'lock2.json')).length === 1);
  } finally { rmSync(dir, { recursive: true, force: true }); }
  process.exit(failed ? 1 : 0);
}

const args = process.argv.slice(2);
if (args.includes('--self-test')) selfTest();
const lockIndex = args.indexOf('--lockfile');
const baseIndex = args.indexOf('--base');
const dirIndex = args.indexOf('--dir');
const valueFlags = new Set(['--dir', '--base', '--lockfile', '--pending']);
const root = dirIndex >= 0 ? args[dirIndex + 1] : args.find((a, i) => !a.startsWith('--') && !valueFlags.has(args[i - 1]));
if (!root || !existsSync(root)) {
  console.error('usage: node scripts/check-site-links.mjs <built site directory | --dir DIR> [--base PATH] [--external] [--lockfile FILE] | --self-test');
  process.exit(2);
}
const pendingIndex = args.indexOf('--pending');
const pending = new Set(pendingIndex >= 0 ? args[pendingIndex + 1].split(',').filter(Boolean) : []);
const base = baseIndex >= 0 ? args[baseIndex + 1] : '';
const result = checkSite(root, base);
const { pages, external } = result;
const problems = result.problems.filter((p) => {
  const m = /: broken (\S+)$/.exec(p);
  return !(m && pending.has(m[1].startsWith(base) ? m[1].slice(base.length) : m[1]));
});
if (lockIndex >= 0) problems.push(...checkLockfile(args[lockIndex + 1]));
console.log(`${pages} pages, ${problems.length} problems`);
for (const p of problems) console.log(`  ${p}`);
if (args.includes('--external')) console.log([...external].sort().join('\n'));
process.exit(problems.length ? 1 : 0);
