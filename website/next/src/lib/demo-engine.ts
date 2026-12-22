// Pure state machine behind the feature previews. `finalState` is what the server renders and what
// reduced motion shows; the player replays the steps one at a time. No DOM access here.
import type { DemoDef, Status, Step } from '@site/feature-demos.ts';

export type Line = { readonly kind: 'cmd' | 'out'; readonly text: string };
export type DemoState = {
  readonly lines: Readonly<Record<string, readonly Line[]>>;
  readonly status: Readonly<Record<string, Status>>;
  readonly texts: Readonly<Record<string, string>>;
  readonly shown: Readonly<Record<string, boolean>>;
};

export const STATUS_LABEL: Record<Status, string> = { '': '', work: 'Working', needs: 'Needs input', done: 'Succeeded', fail: 'Failed', run: 'Running' };

export function initialState(def: DemoDef): DemoState {
  const status: Record<string, Status> = {};
  for (const p of def.panes) status[p.id] = p.st;
  if (def.side?.kind === 'agents') for (const r of def.side.rows) status[r.id] = r.st;
  return { lines: {}, status, texts: { ...(def.texts ?? {}) }, shown: {} };
}

/** Texts that only appear while the script runs start empty; `field` fills them in. */
export function resetState(def: DemoDef): DemoState {
  const s = initialState(def);
  const texts = { ...s.texts };
  for (const st of def.script) if (st.op === 'field') texts[st.key] = '';
  return { ...s, texts };
}

export function applyStep(s: DemoState, step: Step): DemoState {
  switch (step.op) {
    case 'type':
      return { ...s, lines: { ...s.lines, [step.pane]: [...(s.lines[step.pane] ?? []), { kind: 'cmd', text: step.text }] } };
    case 'out':
      return { ...s, lines: { ...s.lines, [step.pane]: [...(s.lines[step.pane] ?? []), ...step.lines.map((text) => ({ kind: 'out' as const, text }))] } };
    case 'status':
      return { ...s, status: { ...s.status, [step.id]: step.st } };
    case 'set':
    case 'field':
      return { ...s, texts: { ...s.texts, [step.key]: step.op === 'set' ? step.value : step.text } };
    case 'show':
      return { ...s, shown: { ...s.shown, [step.el]: true } };
    case 'hide':
      return { ...s, shown: { ...s.shown, [step.el]: false } };
    case 'wait':
      return s;
  }
}

export function finalState(def: DemoDef): DemoState {
  return def.script.reduce(applyStep, resetState(def));
}

/** Commands a visitor can copy: every typed line, in order. */
export function commandsOf(def: DemoDef): string[] {
  return def.script.flatMap((s) => (s.op === 'type' ? [s.text] : []));
}

export type Segment = { readonly cls: string | null; readonly text: string };
const MARK = /\[\[(\w+):([\s\S]*?)\]\]/g;

/** `[[g:text]]` marks (g a d r n k b) become classed segments; nothing is ever treated as HTML. */
export function parseMarks(text: string): Segment[] {
  const out: Segment[] = [];
  let last = 0;
  for (const m of text.matchAll(MARK)) {
    if (m.index > last) out.push({ cls: null, text: text.slice(last, m.index) });
    out.push({ cls: m[1] ?? null, text: m[2] ?? '' });
    last = m.index + m[0].length;
  }
  if (last < text.length) out.push({ cls: null, text: text.slice(last) });
  return out;
}

export function needsCount(def: DemoDef, s: DemoState): number {
  return def.side?.kind === 'agents' ? def.side.rows.filter((r) => s.status[r.id] === 'needs').length : 0;
}
