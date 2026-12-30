// The only place a status chip or a feature claim can come from (PRODUCTION-PLAN section 2).
// Pure data and schema, safe to import anywhere. The rules that read the docs live in claims-check.ts
// (Node only) so that `fs` never reaches a browser chunk.
import { z } from 'zod';

/** Status of a feature claim. `planned` may only be shown on Release status and Changelog. */
export const CLAIM_STATUSES = ['shipped', 'development', 'experimental', 'planned'] as const;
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
export type Surface = 'home' | 'features' | 'download' | 'security' | 'release-status' | 'changelog';

/**
 * Claims the site uses. Add one before writing the sentence it supports; the build fails when a rule in
 * claims-check.ts is broken.
 */
export const CLAIMS = claimsSchema.parse([
  // Changelog: open work. Planned claims may appear only on Release status and Changelog.
  {
    id: 'planned-team-packs',
    text: 'Shareable agent teams and workflows are designed, not built.',
    status: 'planned',
    source: 'help/release-status.md#planned',
  },
  // Features page. Experimental: a row of the Experimental table in release-status.md, which holds the limits. A feature without
  // such a row has no claim and shows no chip. A `development` claim is for behaviour whose docs section says "Not in release <tag>".
  {
    id: 'feature-attention',
    text: 'Agent status comes from recognition or reports your agent sends.',
    status: 'experimental',
    source: 'help/release-status.md#experimental',
    tested: 'Scripted live runs with Claude Code, Codex and OpenCode on one Mac, on builds from December 28.',
    notTested: 'Other agents, including IBM Bob Shell, have not been run live.',
  },
  {
    id: 'feature-handover',
    text: 'Handover between agents rests on the coding-agent integrations.',
    status: 'experimental',
    source: 'help/release-status.md#experimental',
    tested: 'Scripted live runs with Claude Code, Codex and OpenCode on one Mac, on builds from December 28.',
    notTested: 'Other agents, including IBM Bob Shell, have not been run live.',
  },
  {
    id: 'feature-plugins',
    text: 'Plugins and the marketplace.',
    status: 'experimental',
    source: 'help/release-status.md#experimental',
    tested: 'Automated tests only.',
    notTested: 'Not exercised by hand on this release.',
  },
  {
    id: 'feature-remote-hosts',
    text: 'SSH hosts and the Connections view.',
    status: 'experimental',
    source: 'help/release-status.md#experimental',
    tested: 'Tested with a local SSH server or a stand-in ssh: saved hosts, forwards, keys, file copy and recovery.',
    notTested: 'Real remote machines.',
  },
  {
    id: 'feature-agent-browser',
    text: 'The agent browser.',
    status: 'experimental',
    source: 'help/release-status.md#experimental',
    tested: 'Verified headless on Linux.',
    notTested: 'Headed mode and macOS have not been verified.',
  },
  {
    id: 'feature-accessibility',
    text: 'Accessibility.',
    status: 'experimental',
    source: 'help/release-status.md#experimental',
    tested: 'An accessibility tree exists and has unit tests.',
    notTested: 'No screen reader, zoom, or contrast run has happened.',
  },
  {
    id: 'feature-measured',
    text: 'Performance.',
    status: 'experimental',
    source: 'help/release-status.md#experimental',
    tested: 'One recorded baseline on one machine.',
    notTested: 'No comparison with other terminals exists.',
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
    case 'development':
      return 'Development build';
    case 'experimental':
      return 'Experimental';
    case 'planned':
      return 'Planned';
  }
}

export { PROCESS_STATES, PROCESS_STATE_KEYS, type ProcessState } from './states.ts';
