// Lighthouse gates for the exported site: `npm run lhci` (after `npm run build`).
// Serves out/ with scripts/preview.mjs on LH_PORT (default 8716), drives Chromium from Playwright's download over the
// DevTools port, runs Lighthouse (node API) on every page in lighthouse-budgets.json at the mobile and desktop presets,
// takes the median of LH_RUNS runs (default 3), prints a table and exits 1 when a gate fails.
// This is a lab measurement with Lighthouse's simulated throttling, not a field measurement. No network leaves this machine.
// Usage: node scripts/lighthouse.mjs [--json report.json]      LH_RUNS=1 for a quick look; LH_PAGES=/,/features/ to narrow
import { spawn } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import lighthouse from 'lighthouse';
import { chromium } from '@playwright/test';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const cfg = JSON.parse(readFileSync(join(root, 'lighthouse-budgets.json'), 'utf8'));
const port = Number(process.env.LH_PORT ?? 8716);
const debugPort = Number(process.env.LH_DEBUG_PORT ?? 9316);
const runs = Number(process.env.LH_RUNS ?? 3);
const pages = process.env.LH_PAGES ? process.env.LH_PAGES.split(',') : cfg.pages;
const jsonOut = process.argv.includes('--json') ? process.argv[process.argv.indexOf('--json') + 1] : null;
const median = (xs) => [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)];

const server = spawn(process.execPath, ['scripts/preview.mjs'], { cwd: root, env: { ...process.env, PORT: String(port) }, stdio: 'inherit' });
const stopServer = () => server.kill();
process.on('exit', stopServer);
for (let i = 0; ; i += 1) {
  try { if ((await fetch(`http://127.0.0.1:${port}/`)).ok) break; } catch { /* not up yet */ }
  if (i > 100) throw new Error('preview server did not start');
  await new Promise((r) => setTimeout(r, 100));
}

const chrome = await chromium.launch({ args: [`--remote-debugging-port=${debugPort}`, '--no-sandbox'] });
const failures = [];
const results = [];
try {
  for (const preset of ['mobile', 'desktop']) {
    for (const path of pages) {
      const samples = [];
      for (let i = 0; i < runs; i += 1) {
        const flags = { port: debugPort, output: 'json', logLevel: 'error', disableStorageReset: false };
        const config = preset === 'desktop' ? (await import('lighthouse/core/config/desktop-config.js')).default : undefined;
        const r = await lighthouse(`http://127.0.0.1:${port}${path}`, flags, config);
        const a = r.lhr.audits;
        samples.push({
          scores: Object.fromEntries(Object.entries(r.lhr.categories).map(([k, c]) => [k, c.score ?? 0])),
          lcp: a['largest-contentful-paint'].numericValue,
          cls: a['cumulative-layout-shift'].numericValue,
          tbt: a['total-blocking-time'].numericValue,
          unusedJs: a['unused-javascript']?.details?.overallSavingsBytes ?? 0,
          lcpEl: a['largest-contentful-paint-element']?.details?.items?.[0]?.items?.[0]?.node?.snippet ?? '',
          failed: Object.values(r.lhr.audits).filter((x) => x.score === 0 && x.scoreDisplayMode === 'binary').map((x) => x.id),
        });
      }
      const row = {
        preset, path,
        scores: Object.fromEntries(Object.keys(samples[0].scores).map((k) => [k, median(samples.map((s) => s.scores[k]))])),
        lcp: median(samples.map((s) => s.lcp)), cls: median(samples.map((s) => s.cls)), tbt: median(samples.map((s) => s.tbt)),
        unusedJs: median(samples.map((s) => s.unusedJs)), lcpEl: samples[0].lcpEl, failed: [...new Set(samples.flatMap((s) => s.failed))],
      };
      results.push(row);
      for (const [k, min] of Object.entries(cfg.scores)) {
        if (row.scores[k] < min) failures.push(`${preset} ${path}: ${k} ${row.scores[k]} < ${min}${row.failed.length ? ` (failed audits: ${row.failed.join(', ')})` : ''}`);
      }
      if (preset === 'mobile') {
        const m = cfg.mobileMetrics;
        if (row.lcp > m['largest-contentful-paint']) failures.push(`mobile ${path}: LCP ${Math.round(row.lcp)} ms > ${m['largest-contentful-paint']}`);
        if (row.cls > m['cumulative-layout-shift']) failures.push(`mobile ${path}: CLS ${row.cls.toFixed(4)} > ${m['cumulative-layout-shift']}`);
        if (row.tbt > m['total-blocking-time']) failures.push(`mobile ${path}: TBT ${Math.round(row.tbt)} ms > ${m['total-blocking-time']}`);
      }
      console.log(`${preset.padEnd(7)} ${path.padEnd(42)} perf ${row.scores.performance} a11y ${row.scores.accessibility} bp ${row.scores['best-practices']} seo ${row.scores.seo}  LCP ${Math.round(row.lcp)}ms CLS ${row.cls.toFixed(4)} TBT ${Math.round(row.tbt)}ms unusedJS ${Math.round(row.unusedJs)}B`);
    }
  }
} finally {
  await chrome.close();
  stopServer();
}
if (jsonOut) writeFileSync(jsonOut, `${JSON.stringify({ runs, results }, null, 2)}\n`);
if (failures.length) {
  console.error(`\nLighthouse gates FAILED (${failures.length}):\n  ${failures.join('\n  ')}`);
  process.exit(1);
}
console.log(`\nLighthouse gates passed (${results.length} page/preset pairs, median of ${runs}).`);
