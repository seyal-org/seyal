// JS budget for the static export, enforced for EVERY route found in out/.
//   shared allowance: gzipped bytes of the scripts that every route loads (the framework runtime)
//   route cap:        gzipped bytes of everything else a route loads, including its inline scripts
// Limits live in size-baseline.json under `limits`. Raising either number must happen in a PR that
// edits the numbers and gives the reason (see README). Measured values are recorded, not enforced.
// noModule polyfills are excluded because modern browsers skip them. Inline scripts are gzipped one by
// one, which slightly overstates them against a gzipped HTML document; that gap is accepted. Scripts
// that load later (dynamic imports, not present in the HTML) are not visible here: slices that add
// islands must measure those chunks separately.
// Usage: node scripts/check-js-size.mjs                       (after `npm run build`)
//        node scripts/check-js-size.mjs --record [--bundler turbopack|webpack]
import { existsSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gzipSync } from 'node:zlib';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const out = join(root, 'out');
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
  let inline = 0;
  for (const m of html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script>/g)) {
    const attrs = m[1] ?? '';
    if (/\bnoModule\b/i.test(attrs)) continue;
    const src = /\ssrc="([^"]+)"/.exec(attrs)?.[1];
    if (src) {
      const path = decodeURIComponent(src.replace(/^https?:\/\/[^/]+/, '').slice(base.length).split('?')[0] ?? '');
      external.push(path);
    } else if ((m[2] ?? '').trim()) {
      inline += gz(Buffer.from(m[2] ?? ''));
    }
  }
  return { external: [...new Set(external)], inline };
}

const pages = walk(out).filter((f) => f.endsWith('.html')).sort();
if (pages.length === 0) throw new Error('no HTML pages in out/');
const info = pages.map((f) => ({ route: `/${relative(out, f).split(sep).join('/').replace(/index\.html$/, '')}`, ...scriptsOf(f) }));
const sizeOf = (p) => gz(readFileSync(join(out, p)));
const sharedFiles = info.map((i) => i.external).reduce((a, b) => a.filter((x) => b.includes(x)));
const shared = sharedFiles.reduce((n, p) => n + sizeOf(p), 0);
const routes = Object.fromEntries(info.map((i) => [i.route, i.external.filter((p) => !sharedFiles.includes(p)).reduce((n, p) => n + sizeOf(p), i.inline)]));
const measured = { sharedGz: shared, sharedScripts: sharedFiles.length, routeGz: routes };

const args = process.argv.slice(2);
const prior = existsSync(baselinePath) ? JSON.parse(readFileSync(baselinePath, 'utf8')) : {};
if (args.includes('--record')) {
  const bundler = args.includes('--bundler') ? args[args.indexOf('--bundler') + 1] : 'turbopack';
  const next = {
    unit: 'bytes, gzip level 9',
    next: JSON.parse(readFileSync(join(root, 'package.json'), 'utf8')).dependencies.next,
    limits: prior.limits ?? { sharedAllowanceGz: 140000, perRouteCapGz: 35000 },
    measured: { ...(prior.measured ?? {}), [bundler]: measured },
  };
  writeFileSync(baselinePath, `${JSON.stringify(next, null, 2)}\n`);
  console.log(`recorded (${bundler}): shared ${shared} B in ${sharedFiles.length} scripts; routes ${JSON.stringify(routes)}`);
} else {
  if (!prior.limits) throw new Error('size-baseline.json has no limits; see README');
  const { sharedAllowanceGz, perRouteCapGz } = prior.limits;
  const problems = [];
  if (shared > sharedAllowanceGz) problems.push(`shared JS ${shared} B gz exceeds the ${sharedAllowanceGz} B allowance`);
  for (const [r, n] of Object.entries(routes)) if (n > perRouteCapGz) problems.push(`route ${r}: ${n} B gz of route-specific JS exceeds the ${perRouteCapGz} B cap`);
  console.log(`shared ${shared} B gz / ${sharedAllowanceGz}; ${Object.entries(routes).map(([r, n]) => `${r} ${n}`).join(', ')} / ${perRouteCapGz} per route (${pages.length} routes)`);
  if (problems.length) { console.error(`FAILED:\n  ${problems.join('\n  ')}`); process.exit(1); }
  console.log('ok');
}
