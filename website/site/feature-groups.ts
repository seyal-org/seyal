// How /features/ groups the registry in site/features.ts: six sections, each a few features. Every registry entry
// belongs to exactly one group (tests/features.test.ts). The words here are the group's own; each feature keeps its
// text, status and docs from the registry.

export type GroupVisual = 'handover' | 'asks' | 'shot' | 'none';

export type FeatureGroup = {
  readonly id: string;
  readonly title: string;
  readonly lead: string;
  readonly features: readonly string[];
  readonly visual: GroupVisual;
};

export const FEATURE_GROUPS: readonly FeatureGroup[] = [
  {
    id: 'agents',
    title: 'Agents, in the open.',
    lead: 'See who is waiting for you, let agents hand work to each other, let one drive a browser.',
    features: ['attention', 'handover', 'agent-browser'],
    visual: 'handover',
  },
  {
    id: 'always-on',
    title: 'It keeps running.',
    lead: 'Close the window and your shells carry on. Run jobs with no terminal at all.',
    features: ['persistence', 'tasks-jobs', 'headless'],
    visual: 'shot',
  },
  {
    id: 'workspace',
    title: 'Review where you work.',
    lead: 'A checkout for each change, panes you can split and zoom, remote machines beside your local shells.',
    features: ['worktrees-review', 'keyboard-layout', 'remote-hosts'],
    visual: 'shot',
  },
  {
    id: 'automate',
    title: 'Script it. Make it yours.',
    lead: 'Every action has a name you can call, and one file holds your settings.',
    features: ['actions-cli-mcp', 'configuration-themes-plugins', 'plugins'],
    visual: 'shot',
  },
  {
    id: 'trust',
    title: 'You stay in charge.',
    lead: 'Seyal asks before protected actions. It does not sandbox programs.',
    features: ['safety', 'accessibility'],
    visual: 'asks',
  },
  {
    id: 'proof',
    title: 'Where it stands.',
    lead: 'Apple Silicon first, measured on one machine against one baseline.',
    features: ['platforms', 'measured'],
    visual: 'none',
  },
];
