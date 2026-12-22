// Validation of site/demos.ts. Server side and tests only; zod stays out of browser chunks.
import { z } from 'zod';
import { PROCESS_STATE_KEYS } from './states.ts';
import type { BoardRow } from './demos.ts';

const state = z.enum(PROCESS_STATE_KEYS as [string, ...string[]]);

export const boardSchema = z
  .array(
    z.strictObject({
      id: z.string().regex(/^[a-z]+$/),
      name: z.string().min(1).max(16),
      process: z.string().min(1).max(40),
      kind: z.enum(['build', 'test', 'log', 'agent']),
      status: z.strictObject({ from: state, to: state, source: z.enum(['observed', 'claimed']) }).nullable(),
    }),
  )
  .min(4)
  .max(6)
  .superRefine((rows, ctx) => {
    if (new Set(rows.map((r) => r.id)).size !== rows.length)
      ctx.addIssue({ code: 'custom', message: 'duplicate row id' });
    // A status in words exists only for agents (docs/terminal/layout.md): never for a build, test or log.
    for (const r of rows) {
      if (r.kind !== 'agent' && r.status)
        ctx.addIssue({ code: 'custom', message: `${r.id}: only agents have a status` });
      if (r.kind === 'agent' && !r.status)
        ctx.addIssue({ code: 'custom', message: `${r.id}: an agent row needs a status` });
    }
    const statuses = rows.flatMap((r) => (r.status ? [r.status] : []));
    // The single row that needs input is an agent row.
    if (statuses.filter((s) => s.to === 'needs').length !== 1)
      ctx.addIssue({ code: 'custom', message: 'exactly one row must end in needs' });
    if (rows.filter((r) => r.kind !== 'agent').length < 2)
      ctx.addIssue({ code: 'custom', message: 'at least two rows must not be agents' });
    if (!statuses.some((s) => s.from !== s.to))
      ctx.addIssue({ code: 'custom', message: 'at least one row must change state' });
  });

export function parseBoard(rows: readonly BoardRow[]): readonly BoardRow[] {
  return boardSchema.parse(rows) as BoardRow[];
}
