// Scales the scene-runner captures in docs/screens/ used on /features/ to 1600 px wide JPEGs.
// No retouching: only resampling and JPEG compression, with the macOS `sips` tool (no npm dependency).
// Run from website/next: node scripts/make-feature-images.mjs   (provenance table: ASSETS.md)
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const screens = join(root, '..', '..', 'docs', 'screens');
const outDir = join(root, 'public', 'images', 'features');
const names = ['26-activity-sidebar', '07-approval-toast', '09-tabs-agent', '25-session-switcher', '03-split-right', '05-palette-pane', '21-zoomed', '11-light-theme'];

mkdirSync(outDir, { recursive: true });
for (const n of names) {
  const src = join(screens, `${n}.png`);
  if (!existsSync(src)) throw new Error(`missing ${src}`);
  execFileSync('sips', ['-s', 'format', 'jpeg', '-s', 'formatOptions', '70', '--resampleWidth', '1600', src, '--out', join(outDir, `${n}.jpg`)], { stdio: 'ignore' });
  console.log(`wrote public/images/features/${n}.jpg`);
}
