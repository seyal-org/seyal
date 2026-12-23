// Renders the three Open Graph images (public/og/{default,docs,blog}.png, 1200x630) from site/og-svg.ts with sharp
// (an exact-pinned devDependency; only this script loads it) and records the sha256 of each SVG source in
// site/og-sources.json. Dev time only: the PNGs are committed. See ASSETS.md.
// Usage: node scripts/make-og.mjs            rewrite
//        node scripts/make-og.mjs --check    verify the recorded SVG hashes and the committed PNG sizes (no sharp needed)
import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { OG_HEIGHT, OG_IMAGES, OG_WIDTH } from '../site/og.ts';
import { ogSvg } from '../site/og-svg.ts';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const publicDir = join(root, 'public');
const recordPath = join(root, 'site', 'og-sources.json');
const sha = (s) => createHash('sha256').update(s).digest('hex');
const ids = Object.keys(OG_IMAGES);

if (process.argv.includes('--check')) {
  const recorded = JSON.parse(readFileSync(recordPath, 'utf8'));
  const bad = [];
  for (const id of ids) {
    if (recorded[id] !== sha(ogSvg(id, publicDir))) bad.push(`${id}: SVG source differs from site/og-sources.json`);
    const png = readFileSync(join(publicDir, OG_IMAGES[id].path));
    if (png.readUInt32BE(16) !== OG_WIDTH || png.readUInt32BE(20) !== OG_HEIGHT) bad.push(`${id}: PNG is not ${OG_WIDTH}x${OG_HEIGHT}`);
  }
  if (bad.length) throw new Error(bad.join('\n'));
  console.log(`og: ${ids.length} images match their recorded sources`);
} else {
  const { default: sharp } = await import('sharp');
  const record = {};
  mkdirSync(join(publicDir, 'og'), { recursive: true });
  for (const id of ids) {
    const svg = ogSvg(id, publicDir);
    record[id] = sha(svg);
    await sharp(Buffer.from(svg), { density: 72 }).png({ compressionLevel: 9, effort: 10 }).toFile(join(publicDir, OG_IMAGES[id].path));
  }
  writeFileSync(recordPath, `${JSON.stringify(record, null, 2)}\n`);
  console.log(`og: wrote ${ids.length} images and site/og-sources.json`);
}
