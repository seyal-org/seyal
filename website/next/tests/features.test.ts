import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { describe, expect, it } from 'vitest';
import { DEMOS } from '../site/feature-demos.ts';
import { FEATURES, SHOT_COMMIT, docsHref } from '../site/features.ts';
import { PAGES } from '../site/nav.ts';
import { applyStep, finalState, parseMarks, resetState } from '../src/lib/demo-engine.ts';

const DOCS = join(__dirname, '..', '..', 'src', 'content', 'docs');
const SCREENS = join(__dirname, '..', '..', '..', 'docs', 'screens');
const norm = (s: string) =>
  s
    .replace(/[`*]/g, '')
    .replace(/[\u2018\u2019]/g, "'")
    .replace(/[\u201c\u201d]/g, '"')
    .replace(/\s+/g, ' ')
    .toLowerCase();
const read = (p: string) => norm(readFileSync(join(DOCS, p), 'utf8'));
const walk = (d: string): string[] => readdirSync(d).flatMap((n) => (statSync(join(d, n)).isDirectory() ? walk(join(d, n)) : [join(d, n)]));
const corpus = walk(DOCS).map((f) => readFileSync(f, 'utf8')).join('\n');

describe('feature registry', () => {
  it('has unique ids and every anchor is in the table of contents source', () => {
    const ids = FEATURES.map((f) => f.id);
    expect(new Set(ids).size).toBe(ids.length);
    expect(ids).toEqual([
      'attention', 'persistence', 'worktrees-review', 'handover', 'actions-cli-mcp', 'keyboard-layout',
      'configuration-themes-plugins', 'safety', 'remote-hosts', 'agent-browser', 'tasks-jobs', 'headless',
      'accessibility', 'platforms', 'measured',
    ]);
  });

  it('cites docs files that exist, and the docs routes for them are the planned /docs/ paths', () => {
    for (const f of FEATURES) {
      for (const p of [f.docsPath, ...(f.moreDocs ?? [])]) {
        expect(existsSync(join(DOCS, p)), `${f.id}: ${p}`).toBe(true);
        expect(docsHref(p)).toMatch(/^\/docs\/[a-z0-9/-]+\/$/);
      }
      expect(f.proof.some((x) => x.path === f.docsPath), `${f.id}: no proof in its primary docs file`).toBe(true);
    }
  });

  it('every proof phrase appears in the docs file it names', () => {
    for (const f of FEATURES) {
      for (const { path, text } of f.proof) {
        expect(read(path), `${f.id}: "${text}" not in ${path}`).toContain(norm(text));
      }
    }
  });

  it('statuses match the docs wording', () => {
    const status = read('help/release-status.md');
    const experimental = status.slice(status.indexOf('## experimental'), status.indexOf('## not in this release'));
    for (const f of FEATURES) {
      expect(f.status, `${f.id}: Available needs a public release, and none exists`).not.toBe('Available');
      expect(f.status, `${f.id}: Planned belongs on Release status and Changelog only`).not.toBe('Planned');
      if (f.status === 'Experimental') {
        expect(f.experimentalRow, f.id).toBeTruthy();
        expect(experimental, `${f.id}: row "${f.experimentalRow}"`).toContain(`| ${norm(f.experimentalRow ?? '')} |`);
      } else {
        expect(f.experimentalRow, f.id).toBeUndefined();
      }
    }
    expect(status).toContain('the v2026.12.16 github download has been withdrawn');
  });

  it('keeps unmeasured adjectives, competitor-style comparisons and install lines out of the copy', () => {
    const text = FEATURES.flatMap((f) => [f.title, f.lead, ...f.body, f.note ?? '']).join(' ');
    expect(text).not.toMatch(/\b(fast|faster|lightweight|blazing|seamless|powerful|robust|effortless|simply)\b/i);
    expect(text).not.toMatch(/brew install|\.zip/i);
    expect(text).not.toMatch(/\d+x\b|%/);
  });

  it('keeps body copy to four sentences or fewer', () => {
    for (const f of FEATURES) expect(f.body.join(' ').split(/(?<=[.!?])\s+/).length, f.id).toBeLessThanOrEqual(4);
  });

  it('links its screenshots to real captures', () => {
    expect(SHOT_COMMIT).toMatch(/^[0-9a-f]{9}$/);
    for (const s of FEATURES.flatMap((f) => f.shots ?? [])) {
      expect(existsSync(join(SCREENS, `${s.file}.png`)), s.file).toBe(true);
      expect(existsSync(join(__dirname, '..', 'public', 'images', 'features', `${s.file}.jpg`)), s.file).toBe(true);
      expect(s.alt.length).toBeGreaterThan(10);
    }
  });

  it('is listed in the page registry', () => {
    expect(PAGES.some((p) => p.href === '/features/')).toBe(true);
  });
});

describe('demos', () => {
  it('every transcript is labelled a sample and used by one feature', () => {
    const used = FEATURES.flatMap((f) => (f.demo ? [f.demo] : []));
    expect(new Set(used).size).toBe(used.length);
    for (const d of DEMOS) {
      expect(d.caption, d.id).toMatch(/^Sample transcript\./);
      expect(used, d.id).toContain(d.id);
    }
    for (const u of used) expect(DEMOS.some((d) => d.id === u), u).toBe(true);
  });

  it('every command is in the docs', () => {
    for (const d of DEMOS) {
      for (const s of d.script) {
        if (s.op !== 'type') continue;
        const m = /^(seyal --ctl|seyalctl|seyald)\s+(\S+)/.exec(s.text);
        if (!m) {
          expect(s.text, d.id).toMatch(/^(export|printf) /); // plain shell lines from the quick start
          continue;
        }
        const tok = m?.[2] ?? '';
        expect(corpus.includes(tok), `${d.id}: ${s.text}`).toBe(true);
        for (const a of s.text.match(/\b[a-z_]+\.[a-z_]+\b/g) ?? []) if (!/\.(sh|com|toml)$/.test(a)) expect(corpus.includes(a), `${d.id}: action ${a}`).toBe(true);
      }
    }
  });

  it('shows the sample fixtures as such', () => {
    for (const d of DEMOS.filter((x) => x.panes.some((p) => p.tile === 'agent') || x.side?.kind === 'agents')) {
      expect(d.caption, d.id).toMatch(/fixture agent .* not a live model/);
    }
  });

  it('finalState applies every step and starts empty', () => {
    for (const d of DEMOS) {
      expect(Object.values(resetState(d).lines)).toHaveLength(0);
      const fin = finalState(d);
      const cmds = d.script.filter((s) => s.op === 'type').length;
      expect(Object.values(fin.lines).flat().filter((l) => l.kind === 'cmd')).toHaveLength(cmds);
      for (const p of d.panes) expect(d.script.some((s) => 'pane' in s && s.pane === p.id) || p.id === 'x', `${d.id}:${p.id}`).toBe(true);
    }
    const needs = DEMOS.find((d) => d.id === 'needs');
    expect(needs && finalState(needs).status.implement).toBe('needs');
    const safety = DEMOS.find((d) => d.id === 'safety');
    expect(safety && finalState(safety).shown.approval).toBe(true);
    const keys = DEMOS.find((d) => d.id === 'keys');
    expect(keys && finalState(keys).shown.palette).toBe(false);
    expect(keys && finalState(keys).texts['pal-q']).toBe('split');
  });

  it('applyStep is pure', () => {
    const d = DEMOS[0];
    if (!d) throw new Error('no demos');
    const s = resetState(d);
    const t = applyStep(s, { op: 'type', pane: 'zsh', text: 'x' });
    expect(s.lines.zsh).toBeUndefined();
    expect(t.lines.zsh).toHaveLength(1);
  });

  it('parseMarks never yields markup', () => {
    expect(parseMarks('a [[g:b]] <i>c</i>')).toEqual([
      { cls: null, text: 'a ' },
      { cls: 'g', text: 'b' },
      { cls: null, text: ' <i>c</i>' },
    ]);
  });
});

describe('paths', () => {
  it('relative helper is sane', () => {
    expect(relative(DOCS, join(DOCS, 'a.md'))).toBe('a.md');
  });
});
