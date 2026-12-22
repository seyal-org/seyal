// Sample transcripts for the previews on /features/. Everything shown comes from the docs listed in `docs`:
// tests/features.test.ts checks that every action in a typed command appears in one of those files, and that every
// output line is a verbatim phrase (case, markdown and spacing ignored) of one of them. Placeholders (/path/to/project,
// JOB_ID) stand in for the values the docs tell you to substitute. A fixture agent is a short shell script, not a live
// model. Every preview says "Sample". The player (src/components/features/DemoPlayer.tsx) renders the FINAL state on
// the server and replays on request.

/** Agent states as agents.md names them. Only agent panes and rows carry one. */
export type Status = '' | 'work' | 'needs' | 'done' | 'idle';
export type PaneDef = { id: string; name: string; sub: string; tile: 'shell' | 'agent'; st: Status; size?: 'sm' | 'lg' };
export type AgentRow = { id: string; name: string; sub: string; st: Status };

/** Optional second column: the agent list, with a bell count of blocked agents. */
export type Side = { kind: 'agents'; title: string; rows: readonly AgentRow[] };

/** A palette card inside the first pane; its query is typed by a `field` step. */
export type Overlay = { id: string; kind: 'palette'; items: readonly { label: string; key: string }[] };

export type Step =
  | { op: 'type'; pane: string; text: string }
  | { op: 'out'; pane: string; lines: readonly string[] }
  | { op: 'status'; id: string; st: Status }
  | { op: 'wait'; ms: number }
  | { op: 'show' | 'hide'; el: string }
  | { op: 'field'; key: string; text: string };

export type DemoDef = {
  id: string;
  /** Accessible name for the whole preview. */
  label: string;
  caption: string;
  /** Docs files (relative to website/src/content/docs) that every command and output line is checked against. */
  docs: readonly string[];
  panes: readonly PaneDef[];
  side?: Side;
  overlay?: Overlay;
  /** Texts the script fills in (`field`), with their final value filled in by the script. */
  texts?: Readonly<Record<string, string>>;
  script: readonly Step[];
};

const FIX = 'Sample transcript. Abbreviated. IDs vary. A fixture agent (a short shell script), not a live model.';
const SAMPLE = 'Sample transcript. Abbreviated. IDs vary.';
const TOML = ['version = 1', '[ui]', 'appearance = "dark"', 'dark_palette = "aurora"', '[term]', 'font_size = 15'];

export const DEMOS: readonly DemoDef[] = [
  {
    id: 'needs',
    label: 'Starting a fixture agent, waiting until it is blocked and listing agents',
    caption: FIX,
    docs: ['agents/side-by-side.md', 'agents.md'],
    panes: [{ id: 'zsh', name: 'zsh', sub: 'fixture project', tile: 'shell', st: '', size: 'lg' }],
    side: {
      kind: 'agents',
      title: 'Agents',
      rows: [
        { id: 'implement', name: 'implement', sub: 'fixture agent', st: 'work' },
        { id: 'review', name: 'review', sub: 'fixture agent', st: 'idle' },
      ],
    },
    script: [
      { op: 'wait', ms: 300 },
      { op: 'type', pane: 'zsh', text: `seyal --ctl agent.start '{"name":"implement","argv":["/path/to/fake-agent.sh"],"cwd":"/path/to/project"}'` },
      { op: 'type', pane: 'zsh', text: `seyal --ctl agent.wait '{"agents":["implement"],"until":["blocked"],"timeout_ms":10000}'` },
      { op: 'wait', ms: 700 },
      { op: 'status', id: 'implement', st: 'needs' },
      { op: 'out', pane: 'zsh', lines: ['"satisfied": true', '"state": "blocked"'] },
      { op: 'type', pane: 'zsh', text: 'seyal --ctl agent.list' },
    ],
  },
  {
    id: 'persist',
    label: 'A shell variable is still set after the window is closed and reopened',
    caption: 'Sample transcript. Abbreviated. Follows the quick start.',
    docs: ['start/quick-start.md'],
    panes: [{ id: 'main', name: 'zsh', sub: 'quick start', tile: 'shell', st: '', size: 'lg' }],
    script: [
      { op: 'wait', ms: 300 },
      { op: 'type', pane: 'main', text: 'export SEYAL_QUICKSTART=ready' },
      { op: 'out', pane: 'main', lines: ['[[n:Close the window with the red close button, then open Seyal again]]'] },
      { op: 'wait', ms: 1200 },
      { op: 'type', pane: 'main', text: `printf '%s\\n' "$SEYAL_QUICKSTART"` },
      { op: 'out', pane: 'main', lines: ['[[g:ready]]'] },
    ],
  },
  {
    id: 'worktrees',
    label: 'Creating a worktree, running a failing job in it and reading its output',
    caption: SAMPLE,
    docs: ['terminal/test-in-a-worktree.md'],
    panes: [{ id: 'zsh', name: 'zsh', sub: 'worktree walkthrough', tile: 'shell', st: '', size: 'lg' }],
    script: [
      { op: 'wait', ms: 300 },
      { op: 'type', pane: 'zsh', text: `seyal --ctl worktree.create '{"repo":"/path/to/project","name":"fix-login"}'` },
      { op: 'out', pane: 'zsh', lines: ['"branch": "seyal/fix-login"'] },
      { op: 'type', pane: 'zsh', text: `seyal --ctl job.start '{"argv":["./test.sh"],"cwd":"/path/to/project/worktrees/fix-login"}'` },
      { op: 'out', pane: 'zsh', lines: ['"started": true'] },
      { op: 'type', pane: 'zsh', text: `seyal --ctl job.wait '{"job":"j2","timeout_ms":5000}'` },
      { op: 'out', pane: 'zsh', lines: ['[[r:"exit": 1]]'] },
      { op: 'type', pane: 'zsh', text: `seyal --ctl job.output '{"job":"j2"}'` },
      { op: 'out', pane: 'zsh', lines: ['FAIL 2'] },
    ],
  },
  {
    id: 'handover',
    label: 'One fixture agent hands a review task to another and waits for the result',
    caption: FIX,
    docs: ['agents/side-by-side.md', 'agents/coordination.md', 'agents/automation.md'],
    panes: [
      { id: 'implement', name: 'implement', sub: 'fixture agent', tile: 'agent', st: 'work', size: 'sm' },
      { id: 'review', name: 'review', sub: 'fixture agent', tile: 'agent', st: 'idle', size: 'sm' },
      { id: 'ctl', name: 'zsh', sub: 'fixture project', tile: 'shell', st: '', size: 'lg' },
    ],
    script: [
      { op: 'wait', ms: 400 },
      { op: 'type', pane: 'ctl', text: `seyal --ctl agent.handover '{"from":"implement","to":"review","task":"Review the new tests and report missing cases","context":{"notes":"Start in the tests directory."}}'` },
      { op: 'out', pane: 'ctl', lines: ['"delivery": "queued"'] },
      { op: 'status', id: 'review', st: 'work' },
      { op: 'type', pane: 'ctl', text: 'seyal --ctl agent.handovers' },
      { op: 'type', pane: 'ctl', text: `seyal --ctl agent.wait '{"agents":["review"],"until":["done","idle","blocked"],"timeout_ms":30000}'` },
      { op: 'wait', ms: 900 },
      { op: 'status', id: 'review', st: 'done' },
      { op: 'out', pane: 'ctl', lines: ['"satisfied": true'] },
      { op: 'type', pane: 'ctl', text: `seyal --ctl agent.read '{"agent":"review","lines":30}'` },
    ],
  },
  {
    id: 'actions',
    label: 'The same actions from a desktop service and from the headless runtime',
    caption: SAMPLE,
    docs: ['reference/cli.md', 'reference/headless.md'],
    panes: [
      { id: 'ctl', name: 'seyal --ctl', sub: 'desktop', tile: 'shell', st: '', size: 'lg' },
      { id: 'hl', name: 'seyalctl', sub: 'headless', tile: 'shell', st: '', size: 'lg' },
    ],
    script: [
      { op: 'wait', ms: 300 },
      { op: 'type', pane: 'ctl', text: 'seyal --ctl actions.list' },
      { op: 'out', pane: 'ctl', lines: ["[[n:describes the running service's actions, parameters, and permission scopes]]"] },
      { op: 'type', pane: 'ctl', text: 'seyal --ctl help session.read' },
      { op: 'type', pane: 'hl', text: 'seyald --status' },
      { op: 'type', pane: 'hl', text: `seyalctl session.create '{"argv":[]}'` },
      { op: 'type', pane: 'hl', text: 'seyalctl session.list' },
    ],
  },
  {
    id: 'keys',
    label: 'Opening the action palette, then finding and checking the config file',
    caption: 'Sample transcript. Abbreviated.',
    docs: ['configure/configuration.md', 'start/keyboard.md'],
    panes: [
      { id: 'zsh', name: 'zsh', sub: 'palette', tile: 'shell', st: '', size: 'lg' },
      { id: 'cfg', name: 'zsh', sub: 'config file', tile: 'shell', st: '', size: 'lg' },
    ],
    overlay: { id: 'palette', kind: 'palette', items: [{ label: 'Split Pane', key: 'Cmd+D' }, { label: 'Split Pane Down', key: 'Cmd+Shift+D' }] },
    texts: { 'pal-q': 'split' },
    script: [
      { op: 'wait', ms: 300 },
      { op: 'out', pane: 'zsh', lines: ['[[n:Press Cmd+Shift+P on macOS or Ctrl+Shift+P on Linux and type the command you want]]'] },
      { op: 'show', el: 'palette' },
      { op: 'field', key: 'pal-q', text: 'split' },
      { op: 'wait', ms: 1300 },
      { op: 'hide', el: 'palette' },
      { op: 'type', pane: 'cfg', text: 'seyal --ctl config path' },
      { op: 'out', pane: 'cfg', lines: ['~/.config/seyal/config.toml', ...TOML] },
      { op: 'type', pane: 'cfg', text: 'seyal --ctl config check' },
    ],
  },
  {
    id: 'config',
    label: 'Finding the configuration file and checking it',
    caption: 'Sample transcript. Abbreviated. The TOML is the example from the configuration page.',
    docs: ['configure/configuration.md'],
    panes: [{ id: 'cfg', name: 'zsh', sub: 'config file', tile: 'shell', st: '', size: 'lg' }],
    script: [
      { op: 'wait', ms: 300 },
      { op: 'type', pane: 'cfg', text: 'seyal --ctl config path' },
      { op: 'out', pane: 'cfg', lines: ['~/.config/seyal/config.toml', ...TOML] },
      { op: 'type', pane: 'cfg', text: 'seyal --ctl config check' },
      { op: 'out', pane: 'cfg', lines: ['[[n:A TOML syntax error keeps the last good configuration active]]'] },
    ],
  },
  {
    id: 'safety',
    label: 'Previewing a read-only token, then repeating the call with confirm and the digest',
    caption: 'Sample transcript. Abbreviated. IDs and the digest vary.',
    docs: ['reference/mcp.md'],
    panes: [{ id: 'zsh', name: 'zsh', sub: 'token grant', tile: 'shell', st: '', size: 'lg' }],
    script: [
      { op: 'wait', ms: 300 },
      { op: 'type', pane: 'zsh', text: `seyal --ctl token.issue '{"profile":"mcp","kind":"agent","label":"My MCP client","subject":"my-mcp-client","scopes":["read"],"ttl_secs":600}'` },
      { op: 'out', pane: 'zsh', lines: ['[[n:Review the actions, targets, and expiration before repeating the request]]'] },
      { op: 'type', pane: 'zsh', text: `seyal --ctl token.issue '{"profile":"mcp","kind":"agent","label":"My MCP client","subject":"my-mcp-client","scopes":["read"],"ttl_secs":600,"confirm":true,"digest":"DIGEST"}'` },
      { op: 'out', pane: 'zsh', lines: ["[[n:Pass the issued secret as SEYAL_TOKEN through the client's server environment]]"] },
      { op: 'type', pane: 'zsh', text: 'seyal --ctl help token.revoke' },
    ],
  },
  {
    id: 'host',
    label: 'Saving an SSH host and checking it against an unknown host key',
    caption: 'Sample transcript. Abbreviated. Tested against a loopback SSH server only.',
    docs: ['terminal/connecting-machines.md'],
    panes: [{ id: 'z', name: 'zsh', sub: 'saved hosts', tile: 'shell', st: '', size: 'lg' }],
    script: [
      { op: 'type', pane: 'z', text: `seyal --ctl host.add '{"label":"Project server","host":"build.example.com","user":"alice"}'` },
      { op: 'type', pane: 'z', text: `seyal --ctl host.check '{"host_id":"h1"}'` },
      { op: 'out', pane: 'z', lines: ['[[a:host key is unknown or changed. Verify the fingerprint out of band and update known_hosts yourself; nothing was trusted automatically]]'] },
    ],
  },
  {
    id: 'browser',
    label: 'Opening a page, reading its snapshot, clicking and reading events',
    caption: 'Sample transcript. Abbreviated. Verified headless on Linux only.',
    docs: ['terminal/browser.md'],
    panes: [{ id: 'z', name: 'zsh', sub: 'agent browser', tile: 'shell', st: '', size: 'lg' }],
    script: [
      { op: 'type', pane: 'z', text: `seyal --ctl browser.open '{"url":"https://example.com/"}'` },
      { op: 'type', pane: 'z', text: `seyal --ctl browser.snapshot '{"browser":"BROWSER_ID"}'` },
      { op: 'type', pane: 'z', text: `seyal --ctl browser.click '{"browser":"BROWSER_ID","ref":"e3"}'` },
      { op: 'type', pane: 'z', text: `seyal --ctl browser.events '{"browser":"BROWSER_ID"}'` },
    ],
  },
  {
    id: 'jobs',
    label: 'Starting a job, waiting for it and reading its output',
    caption: SAMPLE,
    docs: ['reference/jobs.md'],
    panes: [{ id: 'z', name: 'zsh', sub: 'jobs', tile: 'shell', st: '', size: 'lg' }],
    script: [
      { op: 'type', pane: 'z', text: `seyal --ctl job.start '{"argv":["printf","%s\\n","job is running"]}'` },
      { op: 'out', pane: 'z', lines: ['[[n:Copy the returned job ID]]'] },
      { op: 'type', pane: 'z', text: `seyal --ctl job.wait '{"job":"JOB_ID","timeout_ms":30000}'` },
      { op: 'type', pane: 'z', text: `seyal --ctl job.output '{"job":"JOB_ID","tail_bytes":4096}'` },
    ],
  },
  {
    id: 'headless',
    label: 'Running the headless runtime with no window',
    caption: SAMPLE,
    docs: ['reference/headless.md'],
    panes: [{ id: 'z', name: 'seyalctl', sub: 'headless, no window', tile: 'shell', st: '', size: 'lg' }],
    script: [
      { op: 'type', pane: 'z', text: 'seyald --status' },
      { op: 'type', pane: 'z', text: `seyalctl session.create '{"argv":[]}'` },
      { op: 'type', pane: 'z', text: 'seyalctl session.list' },
      { op: 'type', pane: 'z', text: 'seyald --print-unit launchd' },
      { op: 'out', pane: 'z', lines: ['[[n:Review the executable and socket paths before deploying it]]'] },
    ],
  },
];

export const DEMO_BY_ID: ReadonlyMap<string, DemoDef> = new Map(DEMOS.map((d) => [d.id, d]));
