// Open work, from docs/status.md ("Planned (designed, not built)"). The Changelog is one of the two
// places where a planned item may appear (the other is Release status).

export type Milestone = {
  readonly id: string;
  readonly title: string;
  readonly body: string;
  readonly source: string;
  readonly link?: { readonly label: string; readonly href: string };
};

export const MILESTONES: readonly Milestone[] = [
  {
    id: 'first-public-beta',
    title: 'First public beta',
    body: 'Not scheduled. Gated by developer signing, notarization and build provenance.',
    source: 'website/src/content/docs/help/release-status.md',
    link: { label: 'Issue #26', href: 'https://github.com/seyal-org/seyal/issues/26' },
  },
  {
    id: 'agent-platform',
    title: 'Agent platform',
    body: 'Designed, not built: agent kinds as data profiles, event-sourced runs with monitoring, audit export and orchestration.',
    source: 'docs/status.md',
  },
  {
    id: 'quit-and-background',
    title: 'Quit and background work',
    body: 'Designed, not built: an explicit choice between closing the window and ending everything, with a background notice.',
    source: 'docs/status.md',
  },
];
