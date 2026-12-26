// Open work, from docs/status.md ("Planned (designed, not built)"). The Changelog is one of the two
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
    id: 'release-assurance',
    claim: 'planned-release-assurance',
    title: 'Release assurance',
    body: 'Developer signing, notarization and build provenance remain open for the public beta.',
    source: 'website/src/content/docs/help/release-status.md',
    link: { label: 'Issue #26', href: 'https://github.com/seyal-org/seyal/issues/26' },
  },
  {
    id: 'agent-platform',
    claim: 'planned-agent-platform',
    title: 'Agent platform',
    body: 'Designed, not built: agent kinds as data profiles, event-sourced runs with monitoring, audit export and orchestration.',
    source: 'docs/status.md',
  },
];
