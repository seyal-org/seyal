import { describe, expect, it } from 'vitest';
import { PROCESS_STATES } from '@site/states.ts';
import { BOARD_SAMPLE, PLAIN_TERMINAL, type BoardRow } from '@site/demos.ts';
import { deniedHashes, loadDenylist } from '@site/denylist.ts';
import { parseBoard } from '@site/demos-schema.ts';

const proc = (id: string, kind: BoardRow['kind'] = 'build'): BoardRow => ({ id, name: id, process: id, kind, status: null });
const agent = (id: string, from: 'working' | 'needs' | 'done', to: 'working' | 'needs' | 'done'): BoardRow => ({
  id,
  name: id,
  process: 'a coding agent',
  kind: 'agent',
  status: { from, to, source: 'observed' },
});

describe('board fixture', () => {
  it('is valid: statuses only on agents, one agent that needs input, programs listed without a status', () => {
    const rows = parseBoard(BOARD_SAMPLE);
    expect(rows).toHaveLength(5);
    const withStatus = rows.filter((r) => r.status);
    expect(withStatus.every((r) => r.kind === 'agent')).toBe(true);
    expect(withStatus.filter((r) => r.status?.to === 'needs')).toHaveLength(1);
    expect(withStatus.some((r) => r.status?.to === 'done')).toBe(true);
    expect(rows.filter((r) => r.kind !== 'agent').length).toBeGreaterThanOrEqual(3);
    expect(withStatus.map((r) => r.status?.source).sort()).toEqual(['claimed', 'observed']);
  });

  it('uses only the registry state vocabulary, with the words the app shows', () => {
    expect(Object.values(PROCESS_STATES).map((s) => s.label)).toEqual(['Working', 'Needs input', 'Succeeded']);
    for (const r of BOARD_SAMPLE) {
      if (!r.status) continue;
      expect(PROCESS_STATES[r.status.from]).toBeDefined();
      expect(PROCESS_STATES[r.status.to]).toBeDefined();
    }
  });

  it('rejects an unknown state (failing fixture)', () => {
    const bad = BOARD_SAMPLE.map((r, i) => (i === 1 ? ({ ...r, status: { from: 'working', to: 'blocked', source: 'observed' } } as unknown as BoardRow) : r));
    expect(() => parseBoard(bad)).toThrow();
  });

  it('rejects a status on a build, test or log, and an agent without one', () => {
    const base = [agent('a', 'working', 'needs'), proc('b'), proc('c', 'test'), proc('d', 'log')];
    expect(() => parseBoard(base)).not.toThrow();
    const onProcess = base.map((r, i) => (i === 1 ? { ...r, status: { from: 'working', to: 'done', source: 'observed' } } : r)) as BoardRow[];
    expect(() => parseBoard(onProcess)).toThrow(/only agents have a status/);
    const none = base.map((r, i) => (i === 0 ? { ...r, status: null } : r)) as BoardRow[];
    expect(() => parseBoard(none)).toThrow(/needs a status/);
  });

  it('rejects zero or two rows that need input, too few programs, a static board and duplicates', () => {
    expect(() => parseBoard([agent('a', 'working', 'done'), proc('b'), proc('c'), proc('d')])).toThrow(/exactly one row/);
    expect(() => parseBoard([agent('a', 'working', 'needs'), agent('b', 'working', 'needs'), proc('c'), proc('d')])).toThrow(/exactly one row/);
    expect(() => parseBoard([agent('a', 'working', 'needs'), agent('b', 'working', 'done'), agent('c', 'working', 'done'), proc('d')])).toThrow(/at least two rows/);
    expect(() => parseBoard([agent('a', 'needs', 'needs'), proc('b'), proc('c'), proc('d')])).toThrow(/change state/);
    expect(() => parseBoard([agent('a', 'working', 'needs'), proc('a'), proc('c'), proc('d')])).toThrow(/duplicate/);
  });

  it('keeps the plain terminal free of product names', () => {
    const text = PLAIN_TERMINAL.map((l) => l.text).join(' ');
    expect(PLAIN_TERMINAL.length).toBeGreaterThan(5);
    expect(deniedHashes(text, loadDenylist())).toEqual([]);
    expect(text).not.toMatch(/seyal/i);
    expect(PLAIN_TERMINAL.filter((l) => !l.extra).length).toBeLessThanOrEqual(6);
  });
});
