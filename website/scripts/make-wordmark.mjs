// Deterministic wordmark: "Seyal" built from cells on a 5-wide, 8-row monospace grid defined in code below
// (the same cell motif as the home hero). No font is read, so there is no font licence to track.
// Usage: node scripts/make-wordmark.mjs [outDir]   (default: public). Writes wordmark.svg and og-base.svg.
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

// 5 columns, 8 rows (row 0 is the ascender line, rows 2 to 6 the x-height, row 7 the descender).
const GLYPHS = {
  S: ['.####', '#....', '#....', '.###.', '....#', '....#', '####.', '.....'],
  e: ['.....', '.....', '.###.', '#...#', '#####', '#....', '.###.', '.....'],
  y: ['.....', '.....', '#...#', '#...#', '#...#', '.####', '....#', '.###.'],
  a: ['.....', '.....', '.###.', '....#', '.####', '#...#', '.####', '.....'],
  l: ['.##..', '..#..', '..#..', '..#..', '..#..', '..#..', '.###.', '.....'],
};
const WORD = 'Seyal';
const CELL = 20;
const GAP = 3; // space between cells
const LETTER_GAP = 1; // empty columns between letters
const ACCENT = '#4b82ff';
const PANEL = '#16171b';

const cells = [];
let col = 0;
for (const ch of WORD) {
  const g = GLYPHS[ch];
  g.forEach((row, y) => [...row].forEach((c, x) => c === '#' && cells.push([col + x, y])));
  col += 5 + LETTER_GAP;
}
const cols = col - LETTER_GAP;
const rows = 8;
const w = cols * CELL;
const h = rows * CELL;
const rects = (dx, dy) =>
  cells.map(([x, y]) => `<rect x="${dx + x * CELL + GAP / 2}" y="${dy + y * CELL + GAP / 2}" width="${CELL - GAP}" height="${CELL - GAP}" rx="3"/>`).join('');

const wordmark = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${w} ${h}" width="${w}" height="${h}" role="img" aria-label="Seyal">
<title>Seyal</title>
<g fill="${ACCENT}">${rects(0, 0)}</g>
</svg>
`;
const OW = 1200;
const OH = 630;
const k = 0.68 * OW / w;
const og = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${OW} ${OH}" width="${OW}" height="${OH}">
<rect width="${OW}" height="${OH}" fill="${PANEL}"/>
<g transform="translate(${(OW - w * k) / 2} ${(OH - h * k) / 2}) scale(${k})" fill="${ACCENT}">${rects(0, 0)}</g>
</svg>
`;
const out = process.argv[2] ?? 'public';
mkdirSync(out, { recursive: true });
writeFileSync(join(out, 'wordmark.svg'), wordmark);
writeFileSync(join(out, 'og-base.svg'), og);
console.log(`wrote ${join(out, 'wordmark.svg')} and og-base.svg (${cols}x${rows} cells)`);
