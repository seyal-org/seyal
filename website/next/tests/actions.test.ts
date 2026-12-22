import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { CALLERS, SAMPLE_ACTIONS, SAMPLE_COMMAND, SHOWN_NAMES } from '@site/actions-sample.ts';
import { DOCS_ROOT } from '@site/docs-source.ts';
import { Buf, GLYPHS, clamp, compose, progress, region, routes, unpinnedProgress, type Layout } from '@/components/scenes/actions/cells';

const walk = (dir: string): string[] =>
  readdirSync(dir).flatMap((n) => {
    const p = join(dir, n);
    return statSync(p).isDirectory() ? walk(p) : p.endsWith('.md') ? [p] : [];
  });
const corpus = walk(DOCS_ROOT)
  .map((f) => readFileSync(f, 'utf8'))
  .join('\n');

const layout = (cols = 60, rows = 28): Layout => ({ cols, rows, cw: 8.4, ch: 18, R: region(cols, rows) });
const rowsOf = (b: Buf): string[] =>
  Array.from({ length: b.r }, (_, y) =>
    Array.from({ length: b.c }, (_, x) => GLYPHS[b.g[y * b.c + x] ?? 0] ?? ' ').join(''),
  );

describe('action scene facts', () => {
  it('shows only commands and action names that the docs contain', () => {
    expect(SHOWN_NAMES.length).toBeGreaterThanOrEqual(6);
    for (const name of SHOWN_NAMES) expect(corpus, name).toContain(name);
  });

  it('names the three doors the docs name, and the sample command is the headless one', () => {
    expect(CALLERS.map((c) => c.label)).toEqual(['palette', 'seyalctl', 'MCP']);
    expect(SAMPLE_COMMAND).toBe('seyalctl actions.list');
    expect(corpus).toMatch(/action palette, CLI, socket API, and MCP all expose runtime actions/);
  });
});

describe('scene region', () => {
  it('wide: the right side of the field, with the left 45 percent left to the words; narrow: the whole field', () => {
    const w = region(160, 45, true, 6);
    expect(w.x).toBe(72);
    expect(w.x + w.w).toBeLessThanOrEqual(160 - 2);
    expect(w.y + w.h).toBeLessThanOrEqual(45);
    expect(region(40, 24)).toEqual({ x: 1, y: 1, w: 38, h: 22 });
  });
});

describe('routes scene (cell buffer)', () => {
  it('draws the whole story at the end: callers, registry, command and the three names', () => {
    const X = layout();
    const b = new Buf(X.cols, X.rows);
    b.reset(true);
    routes(b, 1, X);
    const text = rowsOf(b).join('\n');
    for (const s of ['palette', 'seyalctl', 'MCP', 'action registry', `$ ${SAMPLE_COMMAND}`, ...SAMPLE_ACTIONS]) {
      expect(text).toContain(s);
    }
  });

  it('draws nothing but the ruler and the typed command at the very start', () => {
    const X = layout();
    const b = new Buf(X.cols, X.rows);
    b.reset(true);
    routes(b, 0, X);
    const text = rowsOf(b).join('\n');
    expect(text).not.toContain('action registry');
    expect(text).not.toContain('agent.explain');
  });

  it('fits a phone-sized grid without drawing outside it', () => {
    const X = layout(38, 24);
    const b = new Buf(X.cols, X.rows);
    b.reset(true);
    expect(() => routes(b, 1, X)).not.toThrow();
    expect(rowsOf(b).join('\n')).toContain('action registry');
  });

  it('the reflow is the first buffer at 0 and the second at 1', () => {
    const X = layout();
    const a = new Buf(X.cols, X.rows);
    const b = new Buf(X.cols, X.rows);
    const out = new Buf(X.cols, X.rows);
    a.reset(true);
    b.reset(true);
    routes(b, 1, X);
    compose(out, a, b, 0, X);
    expect(rowsOf(out)).toEqual(rowsOf(a));
    compose(out, a, b, 1, X);
    expect(rowsOf(out)).toEqual(rowsOf(b));
  });

  it('progress is bounded and monotonic as the section scrolls', () => {
    const vh = 900;
    let prev = { r: -1, q: -1 };
    for (let top = vh; top >= -(2340 - vh); top -= 60) {
      const p = progress(top, 2340, vh);
      expect(p.r).toBeGreaterThanOrEqual(prev.r);
      expect(p.q).toBeGreaterThanOrEqual(prev.q);
      expect(clamp(p.r)).toBe(p.r);
      expect(clamp(p.q)).toBe(p.q);
      prev = p;
    }
    expect(prev).toEqual({ r: 1, q: 1 });
    expect(progress(vh, 2340, vh)).toEqual({ r: 0, q: 0 });
    expect(unpinnedProgress(vh, vh).r).toBe(0);
    expect(unpinnedProgress(0, vh).q).toBe(1);
  });
});
