import { describe, expect, it } from 'vitest';
import { PROCESS_STATES } from '@site/claims.ts';
import { BOARD_SAMPLE, PLAIN_TERMINAL, type BoardRow } from '@site/demos.ts';
import { parseBoard } from '@site/demos-schema.ts';

const row = (over: Partial<BoardRow>): BoardRow => ({
  id: 'x',
  name: 'x',
  process: 'x',
  kind: 'build',
  from: 'working',
  to: 'working',
  ...over,
});

describe('board fixture', () => {
  it('is valid, with one row that needs you, one that succeeds, and not only agents', () => {
    const rows = parseBoard(BOARD_SAMPLE);
    expect(rows).toHaveLength(5);
    expect(rows.filter((r) => r.to === 'needs')).toHaveLength(1);
    expect(rows.some((r) => r.to === 'done')).toBe(true);
    expect(new Set(rows.map((r) => r.kind)).size).toBeGreaterThan(2);
  });

  it('uses only the registry state vocabulary, with the words the app shows', () => {
    expect(Object.values(PROCESS_STATES).map((s) => s.label)).toEqual(['Working', 'Needs input', 'Succeeded']);
    for (const r of BOARD_SAMPLE) {
      expect(PROCESS_STATES[r.from]).toBeDefined();
      expect(PROCESS_STATES[r.to]).toBeDefined();
    }
  });

  it('rejects an unknown state (failing fixture)', () => {
    const bad = BOARD_SAMPLE.map((r, i) => (i === 0 ? ({ ...r, to: 'blocked' } as unknown as BoardRow) : r));
    expect(() => parseBoard(bad)).toThrow();
  });

  it('rejects zero or two rows that need you, an all-agent board, a static board and duplicates', () => {
    const four = [row({ id: 'a' }), row({ id: 'b' }), row({ id: 'c' }), row({ id: 'd' })];
    expect(() => parseBoard(four)).toThrow(/exactly one row/);
    const two = [
      row({ id: 'a', from: 'working', to: 'needs' }),
      row({ id: 'b', to: 'needs' }),
      row({ id: 'c' }),
      row({ id: 'd' }),
    ];
    expect(() => parseBoard(two)).toThrow(/exactly one row/);
    const agents = [
      row({ id: 'a', kind: 'agent', to: 'needs' }),
      row({ id: 'b', kind: 'agent' }),
      row({ id: 'c', kind: 'agent' }),
      row({ id: 'd', kind: 'agent' }),
    ];
    expect(() => parseBoard(agents)).toThrow(/not all be agents/);
    const dup = [row({ id: 'a', to: 'needs' }), row({ id: 'a' }), row({ id: 'c' }), row({ id: 'd' })];
    expect(() => parseBoard(dup)).toThrow(/duplicate/);
    const still = [row({ id: 'a', from: 'needs', to: 'needs' }), row({ id: 'b' }), row({ id: 'c' }), row({ id: 'd' })];
    expect(() => parseBoard(still)).toThrow(/change state/);
  });

  it('keeps every plain terminal line free of product names', () => {
    expect(PLAIN_TERMINAL.length).toBeGreaterThan(5);
    expect(PLAIN_TERMINAL.map((l) => l.text).join(' ')).not.toMatch(/seyal.*tmux|screen|tmux/i);
  });
});
