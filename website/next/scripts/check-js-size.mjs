// Shared first-load JS budget. Measures the gzipped size of every script the built home page loads
// (out/index.html, nomodule polyfills excluded because modern browsers skip them) and compares it with
// size-baseline.json. Budget = baseline + 10 %. The plan's 120 KB gz ceiling is recorded as data and
// reported when the baseline is above it; it does not fail this check (owner/architect decision).
// Usage: node scripts/check-js-size.mjs [--record]   (run after `npm run build`)
import { readFileSync, readdirSync, statSync, writeFileSync, existsSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gzipSync } from 'node:zlib';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const out = join(root, 'out');
const baselinePath = join(root, 'size-baseline.json');
const CEILING = 120 * 1024;

function walk(dir) {
  return readdirSync(dir).flatMap((n) => {
    const p = join(dir, n);
    return statSync(p).isDirectory() ? walk(p) : [p];
  });
}

const html = readFileSync(join(out, 'index.html'), 'utf8');
const base = process.env.BASE_PATH ?? '';
const srcs = [...new Set([...html.matchAll(/<script\b([^>]*)>/g)]
  .filter((m) => !/\bnoModule\b/i.test(m[1] ?? ''))
  .map((m) => /\ssrc="([^"]+\.js[^"]*)"/.exec(m[1] ?? '')?.[1])
  .filter((s) => s !== undefined))];
if (srcs.length === 0) throw new Error('no script tags found in out/index.html');
const files = srcs.map((s) => join(out, decodeURIComponent(s.replace(/^https?:\/\/[^/]+/, '').slice(base.length).split('?')[0])));
const bytes = files.map((f) => gzipSync(readFileSync(f), { level: 9 }).length);
const total = bytes.reduce((a, b) => a + b, 0);
const stray = walk(out).filter((f) => f.endsWith('.map'));
if (stray.length) throw new Error(`source maps in out/: ${stray.join(', ')}`);

if (process.argv.includes('--record')) {
  const budget = Math.ceil(total * 1.1);
  writeFileSync(baselinePath, `${JSON.stringify({ route: '/', unit: 'bytes gzip level 9', sharedFirstLoadGz: total, budgetGz: budget, ceilingGz: CEILING, baselineOverCeiling: total > CEILING, scripts: srcs.length, next: JSON.parse(readFileSync(join(root, 'package.json'), 'utf8')).dependencies.next }, null, 2)}\n`);
  console.log(`recorded: ${total} B gz in ${srcs.length} scripts, budget ${budget} B`);
} else {
  if (!existsSync(baselinePath)) throw new Error('size-baseline.json missing; run npm run size:record');
  const { budgetGz } = JSON.parse(readFileSync(baselinePath, 'utf8'));
  const msg = `home first-load JS ${total} B gz (${srcs.length} scripts), budget ${budgetGz} B`;
  if (total > budgetGz) { console.error(`FAILED: ${msg}`); process.exit(1); }
  console.log(`ok: ${msg}`);
}
