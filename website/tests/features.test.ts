import { existsSync, readFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import { describe, expect, it } from 'vitest';
import { DEMOS } from '../site/feature-demos.ts';
import { FEATURES, SHOT_COMMIT, docsHref } from '../site/features.ts';
import { PAGES } from '../site/nav.ts';
import { isKnownRoute } from './routes.ts';
import images from '../site/images.json';
import { CLAIMS, claim } from '../site/claims.ts';
import { checkClaims, checkUse } from '../site/claims-check.ts';
import { claimsContext } from '../site/claims-context.ts';
import { imageIdForScreen } from '../site/images.ts';
import { createHash } from 'node:crypto';
import { applyStep, finalState, parseMarks, resetState } from '../src/lib/demo-engine.ts';

const DOCS = join(__dirname, '..', 'src', 'content', 'docs');
const SCREENS = join(__dirname, '..', '..', 'docs', 'screens');
const norm = (s: string) =>
  s
    .replace(/[`*]/g, '')
    .replace(/[\u2018\u2019]/g, "'")
    .replace(/[\u201c\u201d]/g, '"')
    .replace(/\s+/g, ' ')
    .toLowerCase();
const read = (p: string) => norm(readFileSync(join(DOCS, p), 'utf8'));

describe('feature registry', () => {
  it('has unique ids and every anchor is in the table of contents source', () => {
    const ids = FEATURES.map((f) => f.id);
    expect(new Set(ids).size).toBe(ids.length);
    expect(ids).toEqual([
      'attention', 'persistence', 'worktrees-review', 'handover', 'actions-cli-mcp', 'keyboard-layout',
      'configuration-themes-plugins', 'plugins', 'safety', 'remote-hosts', 'agent-browser', 'tasks-jobs', 'headless',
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

  it('statuses match the docs wording, and a proof never rests on a row of a different status', () => {
    const status = read('help/release-status.md');
    const at = (h: string) => status.indexOf(h);
    const sections = [
      { name: 'Supported', from: at('## supported'), to: at('## experimental') },
      { name: 'Experimental', from: at('## experimental'), to: at('## not in this release') },
      { name: 'Not in this release', from: at('## not in this release'), to: at('## planned') },
    ];
    for (const s of sections) expect(s.from, s.name).toBeGreaterThan(-1);
    const sectionOf = (text: string) => {
      const i = status.indexOf(norm(text));
      return i < 0 ? undefined : sections.find((s) => i >= s.from && i < s.to)?.name;
    };
    const experimental = status.slice(sections[1]?.from, sections[1]?.to);
    // The claims rules (site/claims-check.ts) apply to every feature claim on the features surface.
    const used = FEATURES.flatMap((f) => (f.claim ? [{ id: f.claim, surface: 'features' as const }] : []));
    expect([...checkClaims(CLAIMS, claimsContext()), ...checkUse(CLAIMS, used)]).toEqual([]);
    for (const f of FEATURES) {
      const st = f.claim ? claim(f.claim).status : undefined;
      expect(st, `${f.id}: shipped needs a public release, and none exists`).not.toBe('shipped');
      expect(st, `${f.id}: planned belongs on Release status and Changelog only`).not.toBe('planned');
      const rows = f.proof.filter((x) => x.path === 'help/release-status.md').map((x) => sectionOf(x.text));
      if (st === 'experimental') {
        expect(f.experimentalRow, f.id).toBeTruthy();
        expect(experimental, `${f.id}: row "${f.experimentalRow}"`).toContain(`| ${norm(f.experimentalRow ?? '')} |`);
        expect(rows, `${f.id}: an Experimental chip needs a proof from the Experimental table`).toContain('Experimental');
      } else {
        expect(f.experimentalRow, f.id).toBeUndefined();
        expect(rows, `${f.id}: a ${st ?? 'missing'} chip must not rest on an Experimental row`).not.toContain('Experimental');
      }
    }
    expect(status).toContain('signed with an apple developer id and notarized by apple');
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
      const rec = images.images.find((e) => e.id === imageIdForScreen(s.file));
      expect(rec?.sourceSha256, `${s.file} is in site/images.json`).toBe(createHash('sha256').update(readFileSync(join(SCREENS, `${s.file}.png`))).digest('hex'));
      expect(rec?.commit, s.file).toBe(SHOT_COMMIT);
      expect(s.alt.length).toBeGreaterThan(10);
    }
  });

  it('links only to routes that exist', () => {
    for (const f of FEATURES) {
      for (const p of [f.docsPath, ...(f.moreDocs ?? [])]) expect(isKnownRoute(docsHref(p)), `${f.id}: ${docsHref(p)}`).toBe(true);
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

  it('every command names actions from the demo\'s own docs, and every output line is a verbatim docs phrase', () => {
    for (const d of DEMOS) {
      expect(d.docs.length, d.id).toBeGreaterThan(0);
      for (const p of d.docs) expect(existsSync(join(DOCS, p)), `${d.id}: ${p}`).toBe(true);
      const own = d.docs.map(read).join('\n');
      for (const s of d.script) {
        if (s.op === 'type') {
          const m = /^(seyal --ctl|seyalctl|seyald)\s+(\S+)/.exec(s.text);
          if (!m) {
            expect(s.text, d.id).toMatch(/^(export|printf) /); // plain shell lines from the quick start
            expect(own, `${d.id}: ${s.text}`).toContain(norm(s.text.split(' ')[0] ?? ''));
            continue;
          }
          expect(own.includes(norm(m[2] ?? '')), `${d.id}: ${s.text}`).toBe(true);
          for (const a of s.text.match(/\b[a-z_]+\.[a-z_]+\b/g) ?? []) {
            if (!/\.(sh|com|toml)$/.test(a)) expect(own.includes(a), `${d.id}: action ${a} not in ${d.docs.join(', ')}`).toBe(true);
          }
        }
        if (s.op === 'out') {
          for (const line of s.lines) {
            const plain = parseMarks(line).map((x) => x.text).join('');
            expect(own.includes(norm(plain)), `${d.id}: output line "${plain}" is not in ${d.docs.join(', ')}`).toBe(true);
          }
        }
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
      for (const p of d.panes) expect(d.script.some((s) => 'pane' in s && s.pane === p.id) || p.tile === 'agent', `${d.id}:${p.id}`).toBe(true);
    }
    const needs = DEMOS.find((d) => d.id === 'needs');
    expect(needs && finalState(needs).status.implement).toBe('needs');
    expect(needs && finalState(needs).status.review).toBe('idle');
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

describe('feature groups', () => {
  it('put every feature in exactly one group, in registry order within the group', async () => {
    const { FEATURE_GROUPS } = await import('../site/feature-groups.ts');
    const all = FEATURE_GROUPS.flatMap((g) => g.features);
    expect([...all].sort()).toEqual(FEATURES.map((f) => f.id).sort());
    expect(new Set(all).size).toBe(all.length);
    expect(new Set(FEATURE_GROUPS.map((g) => g.id)).size).toBe(FEATURE_GROUPS.length);
    for (const g of FEATURE_GROUPS) {
      const order = g.features.map((id) => FEATURES.findIndex((f) => f.id === id));
      expect(order, g.id).toEqual([...order].sort((a, b) => a - b));
    }
  });
});
