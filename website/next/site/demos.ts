// Fixture data for the Home demos. Everything here is a SAMPLE, labelled as one where it is shown: the
// board is not live and says nothing about how any agent behaves. Process states come from the registry
// in claims.ts; validation is in demos-schema.ts (run when the page is built and in the unit tests).
import type { ProcessState } from './claims.ts';

export type BoardRow = {
  readonly id: string;
  /** What the tab is called. */
  readonly name: string;
  /** The command or program behind it. */
  readonly process: string;
  /** Kind of work, to make the point that it is not only agents. */
  readonly kind: 'build' | 'deploy' | 'test' | 'log' | 'agent';
  /** State before the sample plays, and the state it ends in (the state in the server-rendered HTML). */
  readonly from: ProcessState;
  readonly to: ProcessState;
};

export const BOARD_SAMPLE: readonly BoardRow[] = [
  {
    id: 'build',
    name: 'build',
    process: 'make build',
    kind: 'build',
    from: 'working',
    to: 'working',
  },
  {
    id: 'deploy',
    name: 'deploy',
    process: './deploy.sh staging',
    kind: 'deploy',
    from: 'working',
    to: 'needs',
  },
  {
    id: 'tests',
    name: 'tests',
    process: 'npm test',
    kind: 'test',
    from: 'working',
    to: 'done',
  },
  {
    id: 'logs',
    name: 'logs',
    process: 'tail -f app.log',
    kind: 'log',
    from: 'working',
    to: 'working',
  },
  {
    id: 'agent',
    name: 'refactor',
    process: 'a coding agent',
    kind: 'agent',
    from: 'working',
    to: 'working',
  },
];

/** The plain "before" terminal: the lines of one shell. `t` is the role of a line, for colouring. */
export type PlainLine = {
  readonly t: 'prompt' | 'out' | 'dim' | 'warn';
  readonly text: string;
};
export const PLAIN_TERMINAL: readonly PlainLine[] = [
  { t: 'prompt', text: 'make build' },
  { t: 'out', text: 'compiling 118 files...' },
  { t: 'prompt', text: './deploy.sh staging' },
  { t: 'out', text: 'Proceed? [y/N]' },
  { t: 'prompt', text: 'npm test -- --watch' },
  { t: 'dim', text: '12 passing' },
  { t: 'prompt', text: 'tail -f app.log' },
  { t: 'dim', text: 'GET /health 200' },
  { t: 'dim', text: 'GET /health 200' },
  { t: 'warn', text: 'one shell. Close the window and it all ends.' },
];
