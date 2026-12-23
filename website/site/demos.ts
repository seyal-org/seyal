// Fixture data for the Home demos. Everything here is a SAMPLE, labelled as one where it is shown: the
// board is not live and says nothing about how any particular agent behaves. Process states come from the registry
// in claims.ts; validation is in demos-schema.ts (run when the page is built and in the unit tests).
import type { ProcessState } from './claims.ts';

/** Where a status comes from (docs/agents.md): Seyal read it on the terminal, or the agent or a hook reported it. */
export type StatusSource = 'observed' | 'claimed';

export type AgentStatus = {
  /** State before the sample plays, and the state it ends in (the state in the server-rendered HTML). */
  readonly from: ProcessState;
  readonly to: ProcessState;
  readonly source: StatusSource;
};

export type BoardRow = {
  readonly id: string;
  /** What the tab is called. */
  readonly name: string;
  /** The command or program behind it. */
  readonly process: string;
  readonly kind: 'build' | 'test' | 'log' | 'agent';
  /**
   * A status in words exists only for agents Seyal can tell the state of (docs/terminal/layout.md,
   * docs/agents.md). Any other program is listed as running, without one: `status` is null.
   */
  readonly status: AgentStatus | null;
};

export const BOARD_SAMPLE: readonly BoardRow[] = [
  { id: 'build', name: 'build', process: 'make build', kind: 'build', status: null },
  {
    id: 'refactor',
    name: 'refactor',
    process: 'a coding agent',
    kind: 'agent',
    status: { from: 'working', to: 'needs', source: 'observed' },
  },
  { id: 'tests', name: 'tests', process: 'npm test', kind: 'test', status: null },
  {
    id: 'docs',
    name: 'docs',
    process: 'a coding agent',
    kind: 'agent',
    status: { from: 'working', to: 'done', source: 'claimed' },
  },
  { id: 'logs', name: 'logs', process: 'tail -f app.log', kind: 'log', status: null },
];

/** The plain "before" terminal: the lines of one shell. `t` is the role of a line, for colouring. */
export type PlainLine = {
  readonly t: 'prompt' | 'out' | 'dim' | 'warn';
  readonly text: string;
  /** Decoration that is hidden on narrow screens so the text can stay at a readable size. */
  readonly extra?: true;
};
export const PLAIN_TERMINAL: readonly PlainLine[] = [
  { t: 'prompt', text: 'make build' },
  { t: 'out', text: 'compiling 118 files...' },
  { t: 'prompt', text: './deploy.sh staging' },
  { t: 'out', text: 'Proceed? [y/N]' },
  { t: 'prompt', text: 'npm test -- --watch', extra: true },
  { t: 'dim', text: '12 passing', extra: true },
  { t: 'prompt', text: 'tail -f app.log', extra: true },
  { t: 'dim', text: 'GET /health 200', extra: true },
  { t: 'dim', text: 'GET /health 200', extra: true },
  { t: 'warn', text: 'One shell. Close the window and it all ends.' },
];
