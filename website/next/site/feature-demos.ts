// Sample transcripts for the previews on /features/. Commands come from the cited docs pages (a test checks that
// every `seyal`, `seyalctl` and `seyald` action or flag appears in website/src/content/docs). Outputs are abbreviated
// and IDs are illustrative; a fixture agent is a short shell script, not a live model. Every preview says "Sample".
// The player (src/components/features/DemoPlayer.tsx) renders the FINAL state on the server and replays on request.

export type Status = '' | 'work' | 'needs' | 'done' | 'fail' | 'run';
export type PaneDef = { id: string; name: string; sub: string; tile: 'shell' | 'agent'; st: Status; size?: 'sm' | 'lg' };
export type AgentRow = { id: string; name: string; sub: string; st: Status };

/** Optional second column. `agents`: rows with live chips and a bell badge. `service`: two bound rows.
 * `changes`: segment control and a panel that shows a diff when the `diff` element is shown. */
export type Side =
  | { kind: 'agents'; title: string; rows: readonly AgentRow[] }
  | { kind: 'service'; title: string; note: string }
  | { kind: 'changes'; title: string; empty: string; diff: readonly string[] };

/** Overlays are small cards inside the first pane. `palette` types its query; `approval` is a static card. */
export type Overlay =
  | { id: string; kind: 'palette'; items: readonly { label: string; key: string }[] }
  | { id: string; kind: 'approval'; title: string; detail: string };

export type Step =
  | { op: 'type'; pane: string; text: string }
  | { op: 'out'; pane: string; lines: readonly string[] }
  | { op: 'status'; id: string; st: Status }
  | { op: 'wait'; ms: number }
  | { op: 'set'; key: string; value: string }
  | { op: 'show' | 'hide'; el: string }
  | { op: 'field'; key: string; text: string };

export type DemoDef = {
  id: string;
  /** Accessible name for the whole preview. */
  label: string;
  caption: string;
  panes: readonly PaneDef[];
  side?: Side;
  overlay?: Overlay;
  /** Values the script can overwrite (`set`), with their starting text. */
  texts?: Readonly<Record<string, string>>;
  script: readonly Step[];
};

const FIX = 'Sample transcript. Abbreviated. IDs vary. A fixture agent (a short shell script), not a live model.';
const SAMPLE = 'Sample transcript. Abbreviated. IDs vary.';
const agentNames = ['implement', 'review', 'tests', 'docs', 'lint'];
const TOML = ['version = 1', '[ui]', 'appearance = "dark"', 'dark_palette = "aurora"', '[term]', 'font_size = 15', 'theme = "auto"'];

export const DEMOS: readonly DemoDef[] = [
  {
    id: 'needs',
    label: 'Agent states in the tab list while a script waits for one to block',
    caption: FIX,
    panes: [{ id: 'zsh', name: 'zsh', sub: 'fixture project', tile: 'shell', st: 'run', size: 'lg' }],
    side: { kind: 'agents', title: 'Tabs', rows: agentNames.map((n) => ({ id: n, name: n, sub: 'fixture agent', st: 'work' as const })) },
    script: [
      { op: 'wait', ms: 300 },
      { op: 'type', pane: 'zsh', text: `seyal --ctl agent.start '{"name":"implement","argv":["/path/to/fake-agent.sh"],"cwd":"/path/to/project"}'` },
      { op: 'type', pane: 'zsh', text: `seyal --ctl agent.wait '{"agents":["implement"],"until":["blocked"],"timeout_ms":10000}'` },
      { op: 'wait', ms: 700 },
      { op: 'status', id: 'implement', st: 'needs' },
      { op: 'out', pane: 'zsh', lines: ['[[n:The wait returns when the agent is Blocked.]]'] },
      { op: 'type', pane: 'zsh', text: 'seyal --ctl agent.list' },
      { op: 'status', id: 'zsh', st: 'done' },
    ],
  },
  {
    id: 'persist',
    label: 'A shell variable survives closing and reopening the window',
    caption: 'Sample transcript. Abbreviated. Follows the quick start.',
    panes: [{ id: 'main', name: 'api', sub: 'zsh', tile: 'shell', st: 'run' }],
    side: { kind: 'service', title: 'Service', note: 'When the window closes, the pane dims. The service does not.' },
    texts: { svc: 'Service running', win: 'Open' },
    script: [
      { op: 'wait', ms: 300 },
      { op: 'type', pane: 'main', text: 'export SEYAL_QUICKSTART=ready' },
      { op: 'wait', ms: 600 },
      { op: 'set', key: 'win', value: 'Closed' },
      { op: 'out', pane: 'main', lines: ['[[n:Window closes. The service keeps every shell.]]'] },
      { op: 'wait', ms: 1400 },
      { op: 'set', key: 'win', value: 'Open' },
      { op: 'out', pane: 'main', lines: ['[[n:Window reopens.]]'] },
      { op: 'type', pane: 'main', text: `printf '%s\\n' "$SEYAL_QUICKSTART"` },
      { op: 'out', pane: 'main', lines: ['[[g:ready]]'] },
      { op: 'status', id: 'main', st: 'done' },
    ],
  },
  {
    id: 'worktrees',
    label: 'Creating a worktree, running a job in it and reading its diff',
    caption: SAMPLE,
    panes: [{ id: 'zsh', name: 'fix-login', sub: 'zsh', tile: 'shell', st: 'run', size: 'lg' }],
    side: { kind: 'changes', title: 'Right panel', empty: 'No changes yet.', diff: ['test.sh', '@@ test.sh', '-echo "ok 2"', '+echo "FAIL 2"', '+exit 1'] },
    script: [
      { op: 'wait', ms: 300 },
      { op: 'type', pane: 'zsh', text: `seyal --ctl worktree.create '{"repo":"/path/to/project","name":"fix-login"}'` },
      { op: 'out', pane: 'zsh', lines: ['[[n:Branch seyal/fix-login, checkout under worktrees/.]]'] },
      { op: 'type', pane: 'zsh', text: `seyal --ctl job.start '{"argv":["./test.sh"],"cwd":"/path/to/project/worktrees/fix-login"}'` },
      { op: 'type', pane: 'zsh', text: `seyal --ctl job.wait '{"job":"JOB_ID","timeout_ms":5000}'` },
      { op: 'out', pane: 'zsh', lines: ['[[r:The job exited with an error.]]'] },
      { op: 'show', el: 'diff' },
      { op: 'status', id: 'zsh', st: 'done' },
    ],
  },
  {
    id: 'handover',
    label: 'One agent hands a review task to another and waits for the result',
    caption: FIX,
    panes: [
      { id: 'implement', name: 'implement', sub: 'agent', tile: 'agent', st: 'work', size: 'sm' },
      { id: 'review', name: 'review', sub: 'agent', tile: 'agent', st: '', size: 'sm' },
      { id: 'ctl', name: 'zsh', sub: 'fixture project', tile: 'shell', st: 'run', size: 'lg' },
    ],
    script: [
      { op: 'out', pane: 'implement', lines: ['[[d:writing tests ...]]'] },
      { op: 'out', pane: 'review', lines: ['[[d:waiting for a task]]'] },
      { op: 'wait', ms: 400 },
      { op: 'type', pane: 'ctl', text: `seyal --ctl agent.handover '{"from":"implement","to":"review","task":"Review the new tests and report missing cases","context":{"notes":"Start in the tests directory."}}'` },
      { op: 'status', id: 'review', st: 'work' },
      { op: 'out', pane: 'review', lines: ['[[d:handover from implement received]]'] },
      { op: 'type', pane: 'ctl', text: 'seyal --ctl agent.handovers' },
      { op: 'type', pane: 'ctl', text: `seyal --ctl agent.wait '{"agents":["review"],"until":["done","idle","blocked"],"timeout_ms":30000}'` },
      { op: 'wait', ms: 900 },
      { op: 'status', id: 'review', st: 'done' },
      { op: 'out', pane: 'review', lines: ['[[d:result recorded]]'] },
      { op: 'type', pane: 'ctl', text: `seyal --ctl agent.read '{"agent":"review","lines":30}'` },
      { op: 'status', id: 'ctl', st: 'done' },
    ],
  },
  {
    id: 'actions',
    label: 'The same actions from a desktop service and from the headless runtime',
    caption: SAMPLE,
    panes: [
      { id: 'ctl', name: 'seyal --ctl', sub: 'zsh', tile: 'shell', st: 'run', size: 'lg' },
      { id: 'hl', name: 'seyalctl', sub: 'headless', tile: 'shell', st: 'run', size: 'lg' },
    ],
    script: [
      { op: 'wait', ms: 300 },
      { op: 'type', pane: 'ctl', text: 'seyal --ctl actions.list' },
      { op: 'out', pane: 'ctl', lines: ['[[n:Every action, its parameters and scope.]]'] },
      { op: 'type', pane: 'ctl', text: 'seyal --ctl help session.read' },
      { op: 'type', pane: 'ctl', text: `seyal --ctl session.read '{"session":"SESSION_ID"}'` },
      { op: 'status', id: 'ctl', st: 'done' },
      { op: 'type', pane: 'hl', text: 'seyald --status' },
      { op: 'type', pane: 'hl', text: `seyalctl session.create '{"argv":[]}'` },
      { op: 'type', pane: 'hl', text: 'seyalctl session.list' },
      { op: 'status', id: 'hl', st: 'done' },
    ],
  },
  {
    id: 'keys',
    label: 'Opening the action palette, running Split Pane, then checking the config file',
    caption: 'Sample transcript. Abbreviated.',
    panes: [
      { id: 'zsh', name: 'zsh', sub: 'zsh', tile: 'shell', st: 'run', size: 'lg' },
      { id: 'cfg', name: 'config.toml', sub: 'zsh', tile: 'shell', st: 'run', size: 'lg' },
    ],
    overlay: { id: 'palette', kind: 'palette', items: [{ label: 'Split Pane', key: 'Cmd+D' }, { label: 'Split Pane Down', key: 'Cmd+Shift+D' }] },
    texts: { 'pal-q': 'split' },
    script: [
      { op: 'wait', ms: 300 },
      { op: 'out', pane: 'zsh', lines: ['[[d:Press ]][[k:Cmd+Shift+P]][[d: to open the action palette.]]'] },
      { op: 'show', el: 'palette' },
      { op: 'field', key: 'pal-q', text: 'split' },
      { op: 'wait', ms: 1300 },
      { op: 'hide', el: 'palette' },
      { op: 'out', pane: 'zsh', lines: ['[[g:Split Pane]] runs. Cmd+D is its key.'] },
      { op: 'status', id: 'zsh', st: 'done' },
      { op: 'type', pane: 'cfg', text: 'seyal --ctl config path' },
      { op: 'out', pane: 'cfg', lines: ['~/.config/seyal/config.toml'] },
      { op: 'out', pane: 'cfg', lines: TOML },
      { op: 'type', pane: 'cfg', text: 'seyal --ctl config check' },
      { op: 'status', id: 'cfg', st: 'done' },
    ],
  },
  {
    id: 'config',
    label: 'Finding the configuration file and checking it',
    caption: 'Sample transcript. Abbreviated. The TOML is the example from the configuration page.',
    panes: [{ id: 'cfg', name: 'zsh', sub: 'zsh', tile: 'shell', st: 'run', size: 'lg' }],
    script: [
      { op: 'wait', ms: 300 },
      { op: 'type', pane: 'cfg', text: 'seyal --ctl config path' },
      { op: 'out', pane: 'cfg', lines: ['~/.config/seyal/config.toml', ...TOML] },
      { op: 'type', pane: 'cfg', text: 'seyal --ctl config check' },
      { op: 'out', pane: 'cfg', lines: ['[[n:A syntax error keeps the last good configuration.]]'] },
      { op: 'status', id: 'cfg', st: 'done' },
    ],
  },
  {
    id: 'safety',
    label: 'Issuing a scoped token shows a preview and an approval card',
    caption: 'Sample transcript. Abbreviated. The approval card is on the development build. IDs vary.',
    panes: [{ id: 'zsh', name: 'zsh', sub: 'zsh', tile: 'shell', st: 'run', size: 'lg' }],
    overlay: { id: 'approval', kind: 'approval', title: 'Approval: token.issue', detail: 'profile mcp, scope read, expires in 10 minutes' },
    script: [
      { op: 'wait', ms: 300 },
      { op: 'type', pane: 'zsh', text: `seyal --ctl token.issue '{"profile":"mcp","kind":"agent","label":"My MCP client","subject":"my-mcp-client","scopes":["read"],"ttl_secs":600}'` },
      { op: 'out', pane: 'zsh', lines: ['[[n:A preview of actions, targets and expiry, with a digest.]]'] },
      { op: 'type', pane: 'zsh', text: 'seyal --ctl help token.revoke' },
      { op: 'out', pane: 'zsh', lines: ['[[n:Revoke by token ID.]]'] },
      { op: 'status', id: 'zsh', st: 'needs' },
      { op: 'show', el: 'approval' },
    ],
  },
  {
    id: 'host',
    label: 'Saving an SSH host and checking it',
    caption: 'Sample transcript. Abbreviated. Tested against a loopback SSH server only.',
    panes: [{ id: 'z', name: 'zsh', sub: 'saved hosts', tile: 'shell', st: 'run' }],
    script: [
      { op: 'type', pane: 'z', text: `seyal --ctl host.add '{"label":"Project server","host":"build.example.com","user":"alice"}'` },
      { op: 'type', pane: 'z', text: `seyal --ctl host.check '{"host_id":"HOST_ID"}'` },
      { op: 'out', pane: 'z', lines: ['[[a:The host key is unknown. Verify its fingerprint out of band.]]'] },
      { op: 'status', id: 'z', st: 'needs' },
    ],
  },
  {
    id: 'browser',
    label: 'Opening a page, reading its snapshot, clicking and reading events',
    caption: 'Sample transcript. Abbreviated. Verified headless on Linux only.',
    panes: [{ id: 'z', name: 'zsh', sub: 'agent browser', tile: 'shell', st: 'run' }],
    script: [
      { op: 'type', pane: 'z', text: `seyal --ctl browser.open '{"url":"https://example.com/"}'` },
      { op: 'type', pane: 'z', text: `seyal --ctl browser.snapshot '{"browser":"BROWSER_ID"}'` },
      { op: 'type', pane: 'z', text: `seyal --ctl browser.click '{"browser":"BROWSER_ID","ref":"e3"}'` },
      { op: 'type', pane: 'z', text: `seyal --ctl browser.events '{"browser":"BROWSER_ID"}'` },
      { op: 'status', id: 'z', st: 'done' },
    ],
  },
  {
    id: 'jobs',
    label: 'Starting a job, waiting for it and reading its output',
    caption: SAMPLE,
    panes: [{ id: 'z', name: 'zsh', sub: 'fixture project', tile: 'shell', st: 'run' }],
    script: [
      { op: 'type', pane: 'z', text: `seyal --ctl job.start '{"argv":["./test.sh"],"cwd":"/path/to/project"}'` },
      { op: 'out', pane: 'z', lines: ['[[n:Copy the returned job ID.]]'] },
      { op: 'type', pane: 'z', text: `seyal --ctl job.wait '{"job":"JOB_ID","timeout_ms":30000}'` },
      { op: 'type', pane: 'z', text: `seyal --ctl job.output '{"job":"JOB_ID","tail_bytes":4096}'` },
      { op: 'status', id: 'z', st: 'done' },
    ],
  },
  {
    id: 'headless',
    label: 'Running the headless runtime with no window',
    caption: SAMPLE,
    panes: [{ id: 'z', name: 'seyalctl', sub: 'headless, no window', tile: 'shell', st: 'run' }],
    script: [
      { op: 'type', pane: 'z', text: 'seyald --status' },
      { op: 'type', pane: 'z', text: `seyalctl session.create '{"argv":[]}'` },
      { op: 'type', pane: 'z', text: 'seyalctl session.list' },
      { op: 'type', pane: 'z', text: 'seyald --print-unit launchd' },
      { op: 'out', pane: 'z', lines: ['[[n:Prints a service unit for you to review.]]'] },
      { op: 'status', id: 'z', st: 'done' },
    ],
  },
];

export const DEMO_BY_ID: ReadonlyMap<string, DemoDef> = new Map(DEMOS.map((d) => [d.id, d]));
