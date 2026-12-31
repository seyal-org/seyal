// The only list of features on /features/. Each entry cites the docs page it comes from, takes its status from the
// wording of help/release-status.md, and lists `proof` phrases that must appear in the cited docs (tests/features.test.ts
// reads website/src/content/docs and fails when a phrase, a path or a status no longer matches).
// Status: a feature's `claim` is an entry of site/claims.ts (the only source of a status chip, so its rules apply: shipped needs a
// release, planned never appears here). `components/ClaimChip.tsx` renders it. Features whose docs carry no status marker have none.

export type PreviewKind = 'transcript' | 'table' | 'none';

export type Shot = {
  /** File in docs/screens/ (without extension); the JPEG copy is public/images/features/<file>.jpg. */
  readonly file: string;
  readonly alt: string;
  readonly caption: string;
};

export type Feature = {
  readonly id: string;
  readonly title: string;
  readonly lead: string;
  readonly body: readonly string[];
  readonly note?: string;
  /** Id of the claim in site/claims.ts that gives the status chip; none means no chip (the docs carry no status marker). */
  readonly claim?: string;
  /** Docs file, relative to website/src/content/docs. */
  readonly docsPath: string;
  /** Further docs files the statements rest on. */
  readonly moreDocs?: readonly string[];
  readonly preview: PreviewKind;
  readonly demo?: string;
  readonly shots?: readonly Shot[];
  /** A short label and a command, as in the docs. */
  readonly what?: readonly (readonly [string, string])[];
  /** Phrases (case, markdown and spacing ignored) that must appear in the named docs file. */
  readonly proof: readonly { readonly path: string; readonly text: string }[];
  /** For `Experimental`: the row of release-status.md's Experimental table that holds the limits. */
  readonly experimentalRow?: string;
  readonly link?: { readonly label: string; readonly href: string };
};

/** Scene-runner captures: docs/screens/<file>.png, last changed at this commit. */
export const SHOT_COMMIT = '5495162dd';

export const FEATURES: readonly Feature[] = [
  {
    id: 'attention',
    title: 'See who needs you.',
    lead: 'Leave the rest running.',
    body: [
      'Agents show as Idle, Working, Blocked, Done or Unknown. Each state says whether it was Observed on screen or Claimed by the agent. Cmd+J jumps to the next blocked agent.',
    ],
    note: 'Live runs with Claude Code, Codex and OpenCode on one Mac. Other agents have not been run live.',
    claim: 'feature-attention',
    experimentalRow: 'Coding-agent integrations',
    docsPath: 'agents.md',
    moreDocs: ['agents/coordination.md', 'help/release-status.md'],
    preview: 'transcript',
    demo: 'needs',
    shots: [
      { file: '26-activity-sidebar', alt: 'The Activity panel with Claimed and Observed labels on each row.', caption: 'Activity with claimed and observed labels.' },
      { file: '07-approval-toast', alt: 'An approval request shown while the sessions stay visible.', caption: 'An approval request while sessions stay visible.' },
      { file: '09-tabs-agent', alt: 'Agent state shown in the tab strip.', caption: 'Agent state in the tab strip.' },
    ],
    what: [['It jumps you there', 'Cmd+J'], ['It waits for you, or for a script', 'agent.wait'], ['It shows its evidence', 'agent.explain']],
    proof: [
      { path: 'agents.md', text: 'Observed indicates that Seyal inferred the state from terminal output' },
      { path: 'agents.md', text: 'Claimed indicates that the agent or a hook reported it' },
      { path: 'agents.md', text: 'Cmd+J' },
      { path: 'agents.md', text: 'agent.explain' },
      { path: 'agents/coordination.md', text: 'agent.wait can wait for any or all named agents' },
      { path: 'help/release-status.md', text: 'Live runs with Claude Code, Codex and OpenCode on one Mac' },
    ],
  },
  {
    id: 'persistence',
    title: 'Close the window.',
    lead: 'The shells keep running.',
    body: [
      'A background service owns the shells and the window is a client of it. Reopen the window and you are back in the same shells. If the service restarts, the layout and working directories come back with fresh shells.',
    ],
    note: 'quit.behavior decides what closing the window or pressing Cmd+Q does. The default, ask, prompts when something is running. Seyal keeps up to 16 closed panes for 10 seconds by default.',
    docsPath: 'terminal/session-state.md',
    moreDocs: ['start/quick-start.md', 'start/concepts.md'],
    preview: 'transcript',
    demo: 'persist',
    shots: [{ file: '25-session-switcher', alt: 'The session picker with sessions grouped by host.', caption: 'Host-grouped session picker.' }],
    what: [['Undo a pane close', 'Cmd+Shift+T'], ['Keep projects apart', 'seyal --session work'], ['End everything on purpose', 'seyal --stop-all']],
    proof: [
      { path: 'start/concepts.md', text: 'The background service owns the shells' },
      { path: 'terminal/session-state.md', text: 'restore the layout and working directories with fresh shells' },
      { path: 'terminal/session-state.md', text: 'retains up to 16 closed panes for mux.undo_close_secs seconds (10 by default)' },
      { path: 'terminal/session-state.md', text: 'With the default quit.behavior = "ask", Seyal prompts when the running list has items' },
      { path: 'terminal/session-state.md', text: 'Cmd+Shift+T' },
      { path: 'start/concepts.md', text: 'seyal --session work' },
      { path: 'start/install.md', text: 'seyal --stop-all' },
    ],
  },
  {
    id: 'worktrees-review',
    title: 'One checkout per change.',
    lead: 'Review it beside the terminal.',
    body: [
      'Give each task its own Git worktree and branch, run its tests as a background job and read the diff in the Changes panel. Removing a worktree keeps its branch.',
    ],
    docsPath: 'terminal/git-review.md',
    moreDocs: ['terminal/test-in-a-worktree.md', 'reference/jobs.md'],
    preview: 'transcript',
    demo: 'worktrees',
    what: [['See changed files and the diff', 'Cmd+Shift+G'], ['Snapshot before a risky step', 'checkpoint.create'], ['Preview before you commit or push', 'ship.preview']],
    proof: [
      { path: 'terminal/git-review.md', text: 'Each task gets its own checkout' },
      { path: 'terminal/git-review.md', text: 'the branch seyal/review-tests' },
      { path: 'terminal/git-review.md', text: 'Press Cmd+Shift+G to open Changes' },
      { path: 'terminal/git-review.md', text: 'removes the checkout and preserves its branch' },
      { path: 'terminal/git-review.md', text: 'checkpoint.create' },
      { path: 'terminal/git-review.md', text: 'call ship.preview' },
      { path: 'reference/jobs.md', text: 'Use a managed job for commands such as tests and builds' },
    ],
  },
  {
    id: 'handover',
    title: 'Your agent asks another for a review.',
    lead: 'You hear back when it is done.',
    body: [
      'One agent can give a task to another, in a visible pane and its own Git worktree. Seyal records the handover and delivers it when the receiver is ready and nobody is typing there. The lead waits for the result, sends a follow-up or passes the finding on. You can read, stop or take over any pane.',
    ],
    note: 'Read the pane and verify tests or diffs before treating the task as complete. Live runs with Claude Code, Codex and OpenCode on one Mac; other agents have not been run live.',
    claim: 'feature-handover',
    experimentalRow: 'Coding-agent integrations',
    docsPath: 'agents/coordination.md',
    moreDocs: ['agents/automation.md', 'agents/side-by-side.md', 'help/release-status.md'],
    preview: 'transcript',
    demo: 'handover',
    what: [['Hand it over', 'agent.handover'], ['Wait for the answer', 'agent.await'], ['Take the wheel, then give it back', 'agent.attach, agent.release']],
    proof: [
      { path: 'agents/coordination.md', text: 'delivers it when the receiver is ready and a person is not typing there' },
      { path: 'agents/coordination.md', text: 'The receiving agent reports with agent.result' },
      { path: 'agents/coordination.md', text: 'agent.wait' },
      { path: 'agents/coordination.md', text: 'verify tests or diffs before treating the task as complete' },
      { path: 'agents/coordination.md', text: 'agent.await' },
      { path: 'agents/coordination.md', text: 'agent.release' },
      { path: 'help/release-status.md', text: 'Live runs with Claude Code, Codex and OpenCode on one Mac' },
    ],
  },
  {
    id: 'actions-cli-mcp',
    title: 'Every action is listed.',
    lead: 'Call it from a script, a socket or MCP.',
    body: [
      'actions.list describes the actions of the running service, with their parameters and permission scopes. Call them with the CLI, over the local socket, or through MCP. With the headless runtime there is no window at all.',
    ],
    docsPath: 'reference/cli.md',
    moreDocs: ['reference/socket-api.md', 'reference/mcp.md', 'reference/headless.md'],
    preview: 'transcript',
    demo: 'actions',
    what: [['Teach your agent the CLI', 'seyal --ctl skill'], ['Read one action', 'seyal --ctl help session.read'], ['Follow changes', 'seyal --ctl events']],
    proof: [
      { path: 'reference/cli.md', text: "actions.list describes the running service's actions, parameters, and permission scopes" },
      { path: 'reference/cli.md', text: 'seyal --ctl skill prints an agent guide' },
      { path: 'reference/cli.md', text: 'seyal --ctl help session.read' },
      { path: 'reference/cli.md', text: 'seyal --ctl events' },
      { path: 'reference/headless.md', text: 'without a window or GPU client' },
    ],
  },
  {
    id: 'keyboard-layout',
    title: 'Split panes. Zoom one.',
    lead: 'Find any command by name.',
    body: [
      'Split a pane, give each one its own shell and zoom one when you need the room. Cmd+Shift+P opens the action palette, where you type the command you want.',
    ],
    docsPath: 'start/keyboard.md',
    moreDocs: ['terminal/layout.md', 'configure/configuration.md'],
    preview: 'transcript',
    demo: 'keys',
    shots: [
      { file: '03-split-right', alt: 'A window split into two panes side by side.', caption: 'Split right.' },
      { file: '05-palette-pane', alt: 'The action palette open over a pane.', caption: 'The palette over a pane.' },
      { file: '21-zoomed', alt: 'One pane zoomed to fill the window.', caption: 'A zoomed pane.' },
    ],
    what: [['See your effective keys', 'Keyboard Shortcuts…'], ['Open the action palette', 'Cmd+Shift+P'], ['Split a pane', 'Cmd+D']],
    proof: [
      { path: 'start/keyboard.md', text: 'Open the action palette' },
      { path: 'start/keyboard.md', text: 'Cmd+Shift+P' },
      { path: 'start/keyboard.md', text: 'Cmd+D' },
      { path: 'start/keyboard.md', text: 'Keyboard Shortcuts…' },
      { path: 'terminal/layout.md', text: 'double-click a clear area of the pane header to zoom and restore it' },
      { path: 'configure/configuration.md', text: 'Press Cmd+Shift+P on macOS' },
    ],
  },
  {
    id: 'configuration-themes-plugins',
    title: 'Change everything in one file.',
    lead: 'Pick a theme for light or dark.',
    body: [
      'Settings live in a TOML file that a person or an agent can read and check. A syntax error keeps the last good configuration. Four palettes cover light and dark: Light, Sand, Graphite and Aurora.',
    ],
    docsPath: 'configure/configuration.md',
    moreDocs: ['configure/config-reference.md', 'configure/customize.md'],
    preview: 'transcript',
    demo: 'config',
    shots: [{ file: '11-light-theme', alt: 'The light theme with a selected line in the terminal.', caption: 'The light theme with a selected terminal line.' }],
    what: [['See your effective keys', 'Keyboard Shortcuts…'], ['Bring your terminal colours', 'term.theme_file'], ['Check the file', 'seyal --ctl config check']],
    proof: [
      { path: 'configure/configuration.md', text: 'A TOML syntax error keeps the last good configuration active' },
      { path: 'configure/configuration.md', text: 'Palette: Light' },
      { path: 'configure/configuration.md', text: 'Palette: Aurora' },
      { path: 'configure/configuration.md', text: 'Light and Sand are the themes for light appearance' },
      { path: 'configure/customize.md', text: 'term.theme_file' },
    ],
  },
  {
    id: 'plugins',
    title: 'Plugins.',
    lead: 'Review before you activate.',
    body: [
      'Plugins can run local code under your user account. Seyal separates staging a plugin from activating it, and you approve its request before activation.',
    ],
    note: 'Automated tests only. Plugins and the marketplace were not exercised by hand on this release.',
    claim: 'feature-plugins',
    experimentalRow: 'Plugins and marketplace',
    docsPath: 'configure/plugins.md',
    moreDocs: ['configure/marketplace.md', 'help/release-status.md'],
    preview: 'none',
    proof: [
      { path: 'configure/plugins.md', text: 'Plugins can run local code under your user account' },
      { path: 'configure/plugins.md', text: 'The runtime distinguishes staging a plugin (plugin.stage) from activating it (plugin.activate)' },
      { path: 'configure/plugins.md', text: 'approve its request before activating it' },
      { path: 'help/release-status.md', text: 'Plugins and marketplace | Automated tests only. Not exercised by hand on this release' },
    ],
  },
  {
    id: 'safety',
    title: 'Agents ask.',
    lead: 'You decide.',
    body: [
      'Access tokens are scoped, expire and can be revoked. token.issue first previews the grant, and you repeat the call with confirm and the digest to issue it. Seyal runs programs and agents under your own account.',
    ],
    docsPath: 'reference/mcp.md',
    moreDocs: ['configure/security.md'],
    preview: 'transcript',
    demo: 'safety',
    what: [['Preview a read-only token', 'token.issue'], ['Revoke it', 'token.revoke'], ['Narrow a client', 'SEYAL_SCOPES=read']],
    proof: [
      { path: 'reference/mcp.md', text: 'previews a read-only grant that expires in 10 minutes' },
      { path: 'reference/mcp.md', text: 'before repeating the request with "confirm":true and the returned "digest"' },
      { path: 'reference/mcp.md', text: 'token.revoke' },
      { path: 'reference/mcp.md', text: 'SEYAL_SCOPES' },
      { path: 'configure/security.md', text: 'Seyal runs programs and agents under your own account' },
    ],
  },
  {
    id: 'remote-hosts',
    title: 'Every machine in one place.',
    lead: 'SSH and Kubernetes beside your local shells.',
    body: [
      'Quick Connect opens an SSH address or a saved host with Cmd+Shift+K. The Connections view keeps your hosts, forwards, keys and Kubernetes contexts together. If a connection drops, the pane says what happened and offers the next step. Seyal never trusts a host key for you.',
    ],
    note: 'Tested with a local SSH server and stand-ins for ssh and kubectl. Real remote machines and clusters have not been qualified.',
    claim: 'feature-remote-hosts',
    experimentalRow: 'SSH hosts',
    docsPath: 'terminal/connecting-machines.md',
    moreDocs: ['help/release-status.md'],
    preview: 'transcript',
    demo: 'host',
    what: [['Open Quick Connect', 'Cmd+Shift+K'], ['Check a saved host step by step', 'host.check']],
    proof: [
      { path: 'terminal/connecting-machines.md', text: 'Seyal never trusts a host key for you' },
      { path: 'terminal/connecting-machines.md', text: 'host.check' },
      { path: 'terminal/connecting-machines.md', text: 'Quick Connect' },
      { path: 'help/release-status.md', text: 'Real remote machines have not been qualified' },
    ],
  },
  {
    id: 'agent-browser',
    title: 'A browser an agent can drive.',
    lead: 'Read it, click it, read its errors.',
    body: [
      'An agent can open a page, read its accessible snapshot, click an element by reference and read console messages, page errors and failed requests.',
    ],
    note: 'Verified headless on Linux. Headed mode and macOS have not been verified.',
    claim: 'feature-agent-browser',
    experimentalRow: 'Agent browser',
    docsPath: 'terminal/browser.md',
    moreDocs: ['help/release-status.md'],
    preview: 'transcript',
    demo: 'browser',
    proof: [
      { path: 'terminal/browser.md', text: 'The snapshot lists accessible elements and their references' },
      { path: 'terminal/browser.md', text: 'browser.events to read console messages, page errors, and failed requests' },
      { path: 'help/release-status.md', text: 'Verified headless on Linux. Headed mode and macOS have not been verified' },
    ],
  },
  {
    id: 'tasks-jobs',
    title: 'Run it with no terminal.',
    lead: 'Wait for it, read the output.',
    body: [
      'A job is a command with its own output and exit status. Start it with job.start, wait for it from a script and read what it printed. A wait that times out leaves the job running.',
    ],
    docsPath: 'reference/jobs.md',
    moreDocs: ['terminal/tasks.md'],
    preview: 'transcript',
    demo: 'jobs',
    what: [['Start with no terminal', 'job.start'], ['Wait for the exit', 'job.wait'], ['Read the output', 'job.output']],
    proof: [
      { path: 'reference/jobs.md', text: 'need their own output and exit status' },
      { path: 'reference/jobs.md', text: 'A wait timeout leaves the job running' },
      { path: 'reference/jobs.md', text: 'job.output' },
    ],
  },
  {
    id: 'headless',
    title: 'Same actions, no window.',
    lead: 'No GPU needed.',
    body: [
      'Seyal Core runs terminal sessions, jobs and other workspace actions without a window or GPU client. It ships seyald, seyalctl and seyal-mcp, from a Core archive or a source checkout.',
    ],
    docsPath: 'reference/headless.md',
    preview: 'transcript',
    demo: 'headless',
    what: [['Inspect the daemon', 'seyald --status'], ['Drive it from a script', 'seyalctl'], ['Review the service unit', 'seyald --print-unit launchd']],
    proof: [
      { path: 'reference/headless.md', text: 'without a window or GPU client' },
      { path: 'reference/headless.md', text: 'seyald for the runtime, seyalctl for commands, and seyal-mcp' },
      { path: 'reference/headless.md', text: 'If you received a Core archive' },
      { path: 'reference/headless.md', text: 'For a source checkout' },
      { path: 'reference/headless.md', text: 'seyald --print-unit systemd' },
    ],
  },
  {
    id: 'accessibility',
    title: 'Accessibility.',
    lead: 'Here is the limit.',
    body: [
      'An accessibility tree exists and has unit tests. No screen reader, zoom or contrast run has happened, so Seyal makes no accessibility claim beyond that.',
    ],
    claim: 'feature-accessibility',
    experimentalRow: 'Accessibility',
    docsPath: 'help/release-status.md',
    preview: 'none',
    proof: [{ path: 'help/release-status.md', text: 'An accessibility tree exists and has unit tests. No screen reader, zoom, or contrast run has happened' }],
  },
  {
    id: 'platforms',
    title: 'Apple Silicon first.',
    lead: 'Everything else is stated plainly.',
    body: ['The desktop app targets Apple Silicon macOS. Linux arm64 has run the core and compatibility tests in a container.'],
    docsPath: 'help/platforms.md',
    preview: 'table',
    proof: [
      { path: 'help/platforms.md', text: 'Packaged desktop target. The native window and GPU have been exercised on Apple Silicon' },
      { path: 'help/platforms.md', text: 'Core and terminal compatibility checks have run in a container. Linux desktop and GPU qualification are pending' },
      { path: 'help/platforms.md', text: 'No verified desktop release' },
      { path: 'help/platforms.md', text: 'Unsupported' },
    ],
  },
  {
    id: 'measured',
    title: 'Measured, not described.',
    lead: 'One machine, one baseline.',
    body: [
      'Performance has one recorded baseline on one machine, and no comparison with other terminals exists.',
    ],
    claim: 'feature-measured',
    experimentalRow: 'Performance',
    docsPath: 'help/release-status.md',
    preview: 'none',
    link: { label: 'Read the recorded baseline', href: 'https://github.com/seyal-org/seyal/blob/main/docs/baseline-perf.md' },
    proof: [
      { path: 'help/release-status.md', text: 'One recorded baseline on one machine. No comparison with other terminals exists' },
    ],
  },
];

export const PLATFORM_ROWS: readonly (readonly [string, string])[] = [
  ['Apple Silicon macOS', 'Packaged desktop target. The native window and GPU have been exercised on Apple Silicon.'],
  ['Linux arm64', 'Core and terminal compatibility checks have run in a container. Linux desktop and GPU qualification are pending.'],
  ['Intel Macs and other x86-64 systems', 'No verified desktop release.'],
  ['Windows', 'Unsupported.'],
];

/** Docs URL of a docs file: `terminal/git-review.md` becomes `/docs/terminal/git-review/`, `agents.md` becomes `/docs/agents/`. */
export function docsHref(path: string): string {
  return `/docs/${path.replace(/\.md$/, '')}/`;
}
