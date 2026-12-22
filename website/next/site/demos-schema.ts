// Validation of site/demos.ts. Server side and tests only; zod stays out of browser chunks.
import { z } from 'zod';
import { PROCESS_STATE_KEYS } from './claims.ts';
import type { BoardRow } from './demos.ts';

const state = z.enum(PROCESS_STATE_KEYS as [string, ...string[]]);

export const boardSchema = z
  .array(
    z.strictObject({
      id: z.string().regex(/^[a-z]+$/),
      name: z.string().min(1).max(16),
      process: z.string().min(1).max(40),
      kind: z.enum(['build', 'deploy', 'test', 'log', 'agent']),
      from: state,
      to: state,
    }),
  )
  .min(4)
  .max(6)
  .superRefine((rows, ctx) => {
    const ids = new Set(rows.map((r) => r.id));
    if (ids.size !== rows.length) ctx.addIssue({ code: 'custom', message: 'duplicate row id' });
    // At most one row may end in Needs input: the amber outline marks the single row that needs you.
    if (rows.filter((r) => r.to === 'needs').length !== 1)
      ctx.addIssue({
        code: 'custom',
        message: 'exactly one row must end in needs',
      });
    // The sample must not be only agents.
    if (rows.every((r) => r.kind === 'agent')) ctx.addIssue({ code: 'custom', message: 'rows must not all be agents' });
    if (!rows.some((r) => r.from !== r.to))
      ctx.addIssue({
        code: 'custom',
        message: 'at least one row must change state',
      });
  });

export function parseBoard(rows: readonly BoardRow[]): readonly BoardRow[] {
  return boardSchema.parse(rows) as BoardRow[];
}
