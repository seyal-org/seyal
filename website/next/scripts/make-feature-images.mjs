// Scales the scene-runner captures in docs/screens/ used on /features/ to 600 px and 1600 px wide JPEGs and writes
// site/feature-images.json (sha256 of every source, size of every output; a test checks the sources against it).
// No retouching: only resampling and JPEG compression.
// This is a stopgap that needs the macOS `sips` tool and adds no dependency. Slice 4's scripts/make-images.mjs
// (sharp, AVIF/WebP/JPEG) is the intended pipeline: when the two slices meet, add these captures to its SOURCES list and
// delete this script. Run from website/next:  node scripts/make-feature-images.mjs
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const screens = join(root, '..', '..', 'docs', 'screens');
const outDir = join(root, 'public', 'images', 'features');
const names = ['26-activity-sidebar', '07-approval-toast', '09-tabs-agent', '25-session-switcher', '03-split-right', '05-palette-pane', '21-zoomed', '11-light-theme'];
const WIDTHS = [600, 1600];

try {
  execFileSync('sips', ['--version'], { stdio: 'ignore' });
} catch {
  console.error('This script needs the macOS `sips` tool (see the header comment). The committed JPEGs do not need rebuilding.');
  process.exit(1);
}

mkdirSync(outDir, { recursive: true });
const manifest = {};
for (const n of names) {
  const src = join(screens, `${n}.png`);
  if (!existsSync(src)) throw new Error(`missing ${src}`);
  const outputs = {};
  for (const w of WIDTHS) {
    const out = join(outDir, `${n}-${w}.jpg`);
    execFileSync('sips', ['-s', 'format', 'jpeg', '-s', 'formatOptions', w === 600 ? '72' : '70', '--resampleWidth', String(w), src, '--out', out], { stdio: 'ignore' });
    outputs[w] = statSync(out).size;
  }
  manifest[n] = { source: `docs/screens/${n}.png`, sha256: createHash('sha256').update(readFileSync(src)).digest('hex'), bytes: outputs };
  console.log(`wrote ${n}-600.jpg, ${n}-1600.jpg`);
}
writeFileSync(join(root, 'site', 'feature-images.json'), `${JSON.stringify(manifest, null, 2)}\n`);
