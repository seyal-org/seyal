import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

// Contrast ratios computed from the tokens in the CSS itself (axe cannot see text drawn on gradients).
const read = (p: string) => readFileSync(join(process.cwd(), p), 'utf8');
const css = read('src/components/scenes/needs-you/NeedsYou.module.css');
const globals = read('src/app/globals.css');

type Rgba = [number, number, number, number];
function parseColor(v: string): Rgba {
  const hex = v.trim().match(/^#([0-9a-f]{6})$/i);
  if (hex) {
    const n = parseInt(hex[1] as string, 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255, 1];
  }
  const rgb = v.trim().match(/^rgb\((\d+) (\d+) (\d+)(?: \/ ([\d.]+)%)?\)$/);
  if (rgb) return [Number(rgb[1]), Number(rgb[2]), Number(rgb[3]), rgb[4] ? Number(rgb[4]) / 100 : 1];
  throw new Error(`cannot parse colour ${v}`);
}
const over = (top: Rgba, bottom: Rgba): Rgba => {
  const a = top[3];
  return [0, 1, 2].map((i) => Math.round((top[i] as number) * a + (bottom[i] as number) * (1 - a))).concat(1) as Rgba;
};
const lum = (c: Rgba) => {
  const [r, g, b] = [0, 1, 2].map((i) => {
    const s = (c[i] as number) / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * (r as number) + 0.7152 * (g as number) + 0.0722 * (b as number);
};
const ratio = (a: Rgba, b: Rgba) => {
  const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
  return ((hi as number) + 0.05) / ((lo as number) + 0.05);
};

/** Custom properties declared in the first rule whose selector line contains `selector`. */
function decls(source: string, selector: string): Record<string, string> {
  const start = source.indexOf(selector);
  if (start < 0) return {};
  const body = source.slice(source.indexOf('{', start) + 1, source.indexOf('}', start));
  return Object.fromEntries(
    [...body.matchAll(/(--[\w-]+):\s*([^;]+);/g)].map((m) => [m[1] as string, (m[2] as string).trim()]),
  );
}

const THEMES = {
  dark: decls(globals, ":root[data-theme='dark']"),
  light: decls(globals, ":root[data-theme='light']"),
};
const boardBase = decls(css, '.board {');
const boardOverride = { dark: {}, light: decls(css, ":global(:root[data-theme='light']) .board") };

describe('board colour contrast', () => {
  const STATES = ['working', 'needs', 'done'] as const;
  for (const theme of ['dark', 'light'] as const) {
    const tokens = { ...THEMES[theme], ...boardBase, ...boardOverride[theme] } as Record<string, string>;
    const card = parseColor(tokens['--surface-card'] as string);
    const tray = over(parseColor(tokens['--surface-tray'] as string), card);

    for (const state of STATES) {
      it(`${theme}: flap word "${state}" is at least 4.5:1 on both flap faces`, () => {
        const fg = parseColor(tokens[`--flap-${state}`] as string);
        for (const face of ['--flap-a', '--flap-b']) {
          expect(ratio(fg, parseColor(tokens[face] as string)), `${state} on ${face}`).toBeGreaterThanOrEqual(4.5);
        }
      });
    }

    it(`${theme}: row text is at least 4.5:1 on the row and on the card`, () => {
      for (const bg of [card, tray]) {
        expect(ratio(parseColor(tokens['--text-primary'] as string), bg)).toBeGreaterThanOrEqual(4.5);
        expect(ratio(parseColor(tokens['--text-secondary'] as string), bg)).toBeGreaterThanOrEqual(4.5);
      }
    });

    it(`${theme}: the outline of the row that needs input is at least 3:1 on the card`, () => {
      const line = tokens['--needs-line'] as string;
      const resolved = line.startsWith('var(') ? (tokens[line.slice(4, -1)] as string) : line;
      expect(ratio(parseColor(resolved), card)).toBeGreaterThanOrEqual(3);
    });
  }

  it('the checker itself catches a failing pair (failing fixture)', () => {
    expect(ratio(parseColor('#3662e3'), parseColor('#262831'))).toBeLessThan(4.5);
    expect(ratio(parseColor('#ffffff'), parseColor('#000000'))).toBeCloseTo(21, 0);
  });
});
