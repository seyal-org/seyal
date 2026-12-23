// JS budget for the static export, enforced for EVERY route found in out/.
//   shared allowance: gzipped bytes of the scripts that every route loads (the framework runtime)
//   route cap:        gzipped bytes of everything else a route loads, including its inline scripts
// Limits live in size-baseline.json under `limits`. Raising either number must happen in a PR that
// edits the numbers and gives the reason (see README). Measured values are recorded, not enforced.
// noModule polyfills are excluded because modern browsers skip them. Inline scripts are gzipped one by
// one, which slightly overstates them against a gzipped HTML document; that gap is accepted. Scripts
// that load later (dynamic imports) are not in any HTML. Every chunk in out/_next/static/chunks that no page
// references is a lazy chunk (home hero renderer, palette, ...); each one is capped separately
// (`lazyChunkCapGz`) and compared with the recorded sizes (+10 percent), so the hero renderer cannot grow unnoticed.
// Usage: node scripts/check-js-size.mjs                       (after `npm run build`)
//        node scripts/check-js-size.mjs --record [--bundler turbopack|webpack]   (default build, out/)
//        OUT_DIR=out-plausible node scripts/check-js-size.mjs [--record]          (analytics-on build: key turbopack-plausible)
import { existsSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gzipSync } from 'node:zlib';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const out = join(root, process.env.OUT_DIR ?? 'out'); // OUT_DIR=out-plausible measures the analytics-on variant
// Build variant: the analytics-on build (OUT_DIR=out-plausible) carries one extra lazy chunk, so it has its own recorded baseline.
const variant = process.env.OUT_DIR ? process.env.OUT_DIR.replace(/^out-?/, '') : '';
const baselinePath = join(root, 'size-baseline.json');
const base = process.env.BASE_PATH ?? '';
const gz = (buf) => gzipSync(buf, { level: 9 }).length;

const walk = (dir) => readdirSync(dir).flatMap((n) => {
  const p = join(dir, n);
  return statSync(p).isDirectory() ? walk(p) : [p];
});

const stray = walk(out).filter((f) => f.endsWith('.map'));
if (stray.length) throw new Error(`source maps in out/: ${stray.join(', ')}`);

function scriptsOf(htmlFile) {
  const html = readFileSync(htmlFile, 'utf8');
  const external = [];
  const legacy = [];
  let inline = 0;
  for (const m of html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script[^>]*>/gi)) {
    const attrs = m[1] ?? '';
    const src = /\ssrc="([^"]+)"/.exec(attrs)?.[1];
    const path = src ? decodeURIComponent(src.replace(/^https?:\/\/[^/]+/, '').slice(base.length).split('?')[0] ?? '') : '';
    if (/\btype="application\/(ld\+)?json"/i.test(attrs)) continue; // data blocks (JSON-LD) are not JavaScript
    if (/\bnoModule\b/i.test(attrs)) {
      if (path) legacy.push(path);
      continue;
    }
    if (src) {
      external.push(path);
    } else if ((m[2] ?? '').trim()) {
      inline += gz(Buffer.from(m[2] ?? ''));
    }
  }
  return { external: [...new Set(external)], legacy, inline };
}

// Redirect stubs (meta refresh, no scripts) are not routes a visitor reads; they would empty the shared set.
const isStub = (f) => /http-equiv="refresh"/i.test(readFileSync(f, 'utf8'));
const pages = walk(out).filter((f) => f.endsWith('.html') && !isStub(f)).sort();
if (pages.length === 0) throw new Error('no HTML pages in out/');
const info = pages.map((f) => ({ route: `/${relative(out, f).split(sep).join('/').replace(/index\.html$/, '')}`, ...scriptsOf(f) }));
const sizeOf = (p) => gz(readFileSync(join(out, p)));
const sharedFiles = info.map((i) => i.external).reduce((a, b) => a.filter((x) => b.includes(x)));
const shared = sharedFiles.reduce((n, p) => n + sizeOf(p), 0);
const routes = Object.fromEntries(info.map((i) => [i.route, i.external.filter((p) => !sharedFiles.includes(p)).reduce((n, p) => n + sizeOf(p), i.inline)]));
const referenced = new Set(info.flatMap((i) => [...i.external, ...i.legacy]));
const chunkDir = join(out, '_next', 'static', 'chunks');
const lazyFiles = existsSync(chunkDir)
  ? walk(chunkDir).filter((f) => f.endsWith('.js')).map((f) => relative(out, f).split(sep).join('/')).filter((p) => !referenced.has(`/${p}`) && !referenced.has(p))
  : [];
const lazy = Object.fromEntries(lazyFiles.map((p) => [p, sizeOf(p)]));
const measured = { sharedGz: shared, sharedScripts: sharedFiles.length, routeGz: routes, lazyChunksGz: Object.values(lazy).sort((a, b) => b - a) };

const args = process.argv.slice(2);
const prior = existsSync(baselinePath) ? JSON.parse(readFileSync(baselinePath, 'utf8')) : {};
if (args.includes('--record')) {
  const bundler = (args.includes('--bundler') ? args[args.indexOf('--bundler') + 1] : 'turbopack') + (variant ? `-${variant}` : '');
  const next = {
    unit: 'bytes, gzip level 9',
    next: JSON.parse(readFileSync(join(root, 'package.json'), 'utf8')).dependencies.next,
    limits: prior.limits ?? { sharedAllowanceGz: 146000, perRouteCapGz: 35000, lazyChunkCapGz: 35000 },
    ...(prior.decisions ? { decisions: prior.decisions } : {}),
    measured: { ...(prior.measured ?? {}), [bundler]: measured },
  };
  writeFileSync(baselinePath, `${JSON.stringify(next, null, 2)}\n`);
  console.log(`recorded (${bundler}): shared ${shared} B in ${sharedFiles.length} scripts; routes ${JSON.stringify(routes)}`);
} else {
  if (!prior.limits) throw new Error('size-baseline.json has no limits; see README');
  const { sharedAllowanceGz, perRouteCapGz, lazyChunkCapGz } = prior.limits;
  if (!lazyChunkCapGz) throw new Error('size-baseline.json limits lack lazyChunkCapGz');
  const problems = [];
  if (shared > sharedAllowanceGz) problems.push(`shared JS ${shared} B gz exceeds the ${sharedAllowanceGz} B allowance`);
  for (const [r, n] of Object.entries(routes)) if (n > perRouteCapGz) problems.push(`route ${r}: ${n} B gz of route-specific JS exceeds the ${perRouteCapGz} B cap`);
  for (const [p, n] of Object.entries(lazy)) if (n > lazyChunkCapGz) problems.push(`lazy chunk ${p}: ${n} B gz exceeds the ${lazyChunkCapGz} B cap`);
  if (lazyFiles.length === 0) problems.push('no lazy chunks found: the hero renderer and palette must load on demand');
  // Loose check against the recorded numbers: chunk names are hashed, so compare largest to largest, +10 percent.
  const key = (process.env.SIZE_BUNDLER ?? 'turbopack') + (variant ? `-${variant}` : '');
  const recorded = prior.measured?.[key]?.lazyChunksGz;
  if (variant && !recorded) problems.push(`no recorded lazy-chunk baseline for the ${variant} build: run OUT_DIR=${process.env.OUT_DIR} npm run size:record and say why`);
  if (recorded) {
    const now = Object.values(lazy).sort((a, b) => b - a);
    now.forEach((n, i) => {
      const r = recorded[i];
      if (r === undefined) problems.push(`lazy chunk of ${n} B gz is not in the recorded baseline: run npm run size:record in this PR and say why`);
      else if (n > Math.ceil(r * 1.1)) problems.push(`lazy chunk #${i + 1} is ${n} B gz, more than 10 percent over the recorded ${r} B: re-record in this PR and say why`);
    });
  }
  console.log(`lazy chunks (gz): ${Object.values(lazy).sort((a, b) => b - a).join(', ')} / ${lazyChunkCapGz} each`);
  console.log(`shared ${shared} B gz / ${sharedAllowanceGz}; ${Object.entries(routes).map(([r, n]) => `${r} ${n}`).join(', ')} / ${perRouteCapGz} per route (${pages.length} routes)`);
  if (problems.length) { console.error(`FAILED:\n  ${problems.join('\n  ')}`); process.exit(1); }
  console.log('ok');
}
