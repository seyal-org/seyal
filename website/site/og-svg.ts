// SVG source of the Open Graph images. The wordmark rectangles come from public/og-base.svg (written by
// scripts/make-wordmark.mjs); labels are drawn from a 5 by 7 cell bitmap defined here, so no font is read and
// the output does not depend on the machine. Node only (reads the wordmark and app icon). Used by scripts/make-og.mjs and tests.
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { OG_HEIGHT, OG_IMAGES, OG_WIDTH, type OgId } from './og.ts';

const GLYPHS: Readonly<Record<string, readonly string[]>> = {
  B: ['####.', '#...#', '#...#', '####.', '#...#', '#...#', '####.'],
  C: ['.####', '#....', '#....', '#....', '#....', '#....', '.####'],
  D: ['####.', '#...#', '#...#', '#...#', '#...#', '#...#', '####.'],
  G: ['.####', '#....', '#....', '#.###', '#...#', '#...#', '.###.'],
  L: ['#....', '#....', '#....', '#....', '#....', '#....', '#####'],
  O: ['.###.', '#...#', '#...#', '#...#', '#...#', '#...#', '.###.'],
  S: ['.####', '#....', '#....', '.###.', '....#', '....#', '####.'],
};

const PANEL = '#16171b';
const ACCENT = '#4b82ff';
const MUTED = '#8b909c';
const CELL = 16;
const GAP = 3;

function labelCells(text: string): { svg: string; width: number } {
  const rects: string[] = [];
  let col = 0;
  for (const ch of text) {
    const g = GLYPHS[ch];
    if (!g) throw new Error(`no glyph for ${ch}`);
    g.forEach((row, y) => [...row].forEach((c, x) => c === '#' && rects.push(`<rect x="${(col + x) * CELL + GAP / 2}" y="${y * CELL + GAP / 2}" width="${CELL - GAP}" height="${CELL - GAP}" rx="3"/>`)));
    col += 6;
  }
  return { svg: rects.join(''), width: (col - 1) * CELL };
}

/** The 1200 by 630 SVG for one image id. */
export function ogSvg(id: OgId, publicDir: string): string {
  const base = readFileSync(join(publicDir, 'og-base.svg'), 'utf8');
  const group = /<g transform="[^"]*" fill="[^"]*">[\s\S]*?<\/g>/.exec(base)?.[0];
  if (!group) throw new Error('public/og-base.svg has no wordmark group: run node scripts/make-wordmark.mjs');
  const icon = readFileSync(join(publicDir, 'icon.svg'), 'utf8');
  const mark = icon.replace(/<svg[^>]*>/, '<svg x="535" y="54" width="130" height="130" viewBox="0 0 1024 1024">').trim();
  const label = OG_IMAGES[id].label;
  const parts = [
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${OG_WIDTH} ${OG_HEIGHT}" width="${OG_WIDTH}" height="${OG_HEIGHT}">`,
    `<rect width="${OG_WIDTH}" height="${OG_HEIGHT}" fill="${PANEL}"/>`,
    mark,
    group,
    `<rect y="${OG_HEIGHT - 10}" width="${OG_WIDTH}" height="10" fill="${ACCENT}"/>`,
  ];
  if (label) {
    const l = labelCells(label);
    parts.push(`<g transform="translate(${(OG_WIDTH - l.width) / 2} 470)" fill="${MUTED}">${l.svg}</g>`);
  }
  parts.push('</svg>', '');
  return parts.join('\n');
}
