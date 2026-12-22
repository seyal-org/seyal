// The only place a status chip or a feature claim can come from (PRODUCTION-PLAN section 2).
// Pure data and schema, safe to import anywhere. The rules that read the docs live in claims-check.ts
// (Node only) so that `fs` never reaches a browser chunk.
import { z } from 'zod';

/** Status of a feature claim. `planned` may only be shown on Release status and Changelog. */
export const CLAIM_STATUSES = ['shipped', 'preview', 'experimental', 'planned'] as const;
export type ClaimStatus = (typeof CLAIM_STATUSES)[number];

export const claimSchema = z.strictObject({
  id: z.string().regex(/^[a-z0-9]+(-[a-z0-9]+)*$/),
  text: z.string().min(1),
  status: z.enum(CLAIM_STATUSES),
  /** Release tag, for `shipped` only. */
  since: z
    .string()
    .regex(/^v\d{4}\.\d{2}\.\d{2}$/)
    .optional(),
  /** Docs path under website/src/content/docs, with an optional `#anchor`. */
  source: z.string().regex(/^[a-z0-9/_-]+\.md(#[a-z0-9-]+)?$/),
  tested: z.string().min(1).optional(),
  notTested: z.string().min(1).optional(),
});
export type Claim = z.infer<typeof claimSchema>;

export const claimsSchema = z.array(claimSchema).superRefine((list, ctx) => {
  const seen = new Set<string>();
  list.forEach((c, i) => {
    if (seen.has(c.id))
      ctx.addIssue({
        code: 'custom',
        message: `duplicate claim ${c.id}`,
        path: [i, 'id'],
      });
    seen.add(c.id);
  });
});

/** Surfaces a claim can be rendered on. */
export type Surface = 'home' | 'features' | 'download' | 'release-status' | 'changelog';

/**
 * Claims the site uses. Add one before writing the sentence it supports; the build fails when a rule in
 * claims-check.ts is broken. Cmd+J is in the released app for blocked agents; the development branch also
 * visits panes with pending requests ("Not in release 2026.12.16" in the docs), and no public release is
 * current, so the chip says Preview.
 */
export const CLAIMS = claimsSchema.parse([
  {
    id: 'jump-to-blocked',
    text: 'Cmd+J jumps to the next agent that is blocked, and on the development branch to panes with pending requests.',
    status: 'preview',
    source: 'terminal/notifications.md#check-the-bell',
  },
]);

export function claim(id: string): Claim {
  const found = CLAIMS.find((c) => c.id === id);
  if (!found) throw new Error(`unknown claim ${id}`);
  return found;
}

/** Chip text for a claim status. */
export function claimChipLabel(c: Claim): string {
  switch (c.status) {
    case 'shipped':
      return `Shipped in ${c.since ?? 'a release'}`;
    case 'preview':
      return 'Preview';
    case 'experimental':
      return 'Experimental';
    case 'planned':
      return 'Planned';
  }
}

export { PROCESS_STATES, PROCESS_STATE_KEYS, type ProcessState } from './states.ts';
