// Open work, from the design notes and docs/status.md. The Changelog is one of the two
// places where a planned item may appear (the other is Release status).

export type Milestone = {
  readonly id: string;
  readonly title: string;
  readonly body: string;
  /** Id of the `planned` claim in site/claims.ts. */
  readonly claim: string;
  readonly source: string;
  readonly link?: { readonly label: string; readonly href: string };
};

export const MILESTONES: readonly Milestone[] = [
  {
    id: 'team-packs',
    claim: 'planned-team-packs',
    title: 'Shareable agent teams',
    body: 'Designed, not built: a portable file that describes a team of agents, its workflow, permissions and budgets, which you can share.',
    source: 'docs/design/agent-teams.md',
  },
];
