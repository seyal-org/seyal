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
 * claims-check.ts is broken. Cmd+J is in the released app for blocked agents; the development branch also
 * visits panes with pending requests ("Not in release 2026.12.16" in the docs), and no public release is
 * current, so the chip says Development build.
 */
export const CLAIMS = claimsSchema.parse([
  {
    id: 'jump-to-blocked',
    text: 'Cmd+J jumps to the next agent that is blocked, and on the development branch to panes with pending requests.',
    status: 'development',
    source: 'terminal/notifications.md#check-the-bell',
  },
  // Security page: points whose text only holds for the development build.
  ...(
    [
      ['mcp', 'reference/mcp.md', 'MCP defaults on the development build'],
      ['approvals', 'terminal/notifications.md', 'The approval card withholds Allow until the request is scrolled through'],
      ['programs-in-panes', 'configure/security.md', 'Programs inside a pane or a managed job get scoped access'],
    ] as const
  ).map(([id, source, text]) => ({ id: `security-${id}`, text, status: 'development' as const, source })),
  // Changelog: open work. Planned claims may appear only on Release status and Changelog.
  {
    id: 'planned-first-public-beta',
    text: 'The first public beta waits on developer signing, notarization and build provenance.',
    status: 'planned',
    source: 'help/release-status.md#not-in-this-release',
  },
  {
    id: 'planned-agent-platform',
    text: 'An agent platform with orchestration and monitored runs is designed, not built.',
    status: 'planned',
    source: 'help/release-status.md#planned',
  },
  // Features page. Development build: the cited docs mark part of the page "Not in release <tag>". Experimental: a row of the
  // Experimental table in release-status.md, which holds the limits. Features whose docs carry neither (background jobs,
  // headless runtime, platform support) have no claim and show no chip.
  ...(
    [
      ['persistence', 'terminal/session-state.md'],
      ['worktrees-review', 'terminal/git-review.md'],
      ['actions-cli-mcp', 'reference/cli.md'],
      ['keyboard-layout', 'start/keyboard.md'],
      ['configuration-themes-plugins', 'configure/configuration.md'],
      ['safety', 'reference/mcp.md'],
    ] as const
  ).map(([id, source]) => ({
    id: `feature-${id}`,
    text: `The ${id} feature has parts that are only on the development branch.`,
    status: 'development' as const,
    source,
  })),
  {
    id: 'feature-attention',
    text: 'Agent status comes from recognition or reports your agent sends.',
    status: 'experimental',
    source: 'help/release-status.md#experimental',
    tested: 'Tests use stand-in agents.',
    notTested: 'Live sessions with Claude Code and Codex have not been run.',
  },
  {
    id: 'feature-handover',
    text: 'Handover between agents rests on the coding-agent integrations.',
    status: 'experimental',
    source: 'help/release-status.md#experimental',
    tested: 'Tests use stand-in agents.',
    notTested: 'Live sessions with Claude Code and Codex have not been run.',
  },
  {
    id: 'feature-plugins',
    text: 'Plugins and the marketplace.',
    status: 'experimental',
    source: 'help/release-status.md#experimental',
    tested: 'Unit tests only; nothing was run on the released app.',
    notTested: 'Not exercised on the released app for this review.',
  },
  {
    id: 'feature-remote-hosts',
    text: 'Saved SSH hosts.',
    status: 'experimental',
    source: 'help/release-status.md#experimental',
    tested: 'Run against a loopback SSH server: saving a host, the refusal of an unknown host key, host.check, host.connect, host.status and host.disconnect.',
    notTested: 'Real remote machines, port forwards, file copy and remote.exec.',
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
