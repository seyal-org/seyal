import { doc } from './sources.ts';

// The twelve security and privacy points, from website/CONTENT.md and docs/security.md. Every point
// names the files it comes from. Nothing here claims a certification, audit or sandbox. Text marked
// a point with a `claim` describes the development build and is not in the withdrawn 2026.12.16 release.

export type SecurityPoint = {
  readonly id: string;
  readonly title: string;
  readonly body: string;
  readonly sources: readonly string[];
  /** Id of the development-build claim in site/claims.ts: part of the text only holds for the development build. */
  readonly claim?: string;
};

export const SECURITY_POINTS: readonly SecurityPoint[] = [
  {
    id: 'local-only',
    title: 'Local only.',
    body: 'One owner-only Unix socket (directory 0700, socket 0600, peer uid checked). No network transport.',
    sources: ['docs/security.md'],
  },
  {
    id: 'default-deny',
    title: 'Default deny.',
    body: 'Only registered actions can be called. Each one has a scope: `read`, `input`, `task`, `control`, `admin`, `approve`.',
    sources: ['docs/security.md'],
  },
  {
    id: 'tokens',
    title: 'Tokens.',
    body: 'Random, stored as SHA-256, expire within 30 days at most, revocable, checked again on every request. Issuing one needs `approve`.',
    sources: ['docs/security.md', doc('reference/mcp.md')],
  },
  {
    id: 'mcp',
    title: 'MCP.',
    body: 'The shared profile has no approval authority, no secrets, no clipboard and no remote-host targets. It was off by default in the withdrawn 2026.12.16 build. On the development build it is on for fresh installs, and existing installs keep their choice.',
    sources: [doc('reference/mcp.md'), 'docs/mcp-permissions.md'],
    claim: 'security-mcp',
  },
  {
    id: 'approvals',
    title: 'Approvals.',
    body: 'Bound to the caller, the exact action and parameters, a nonce, an expiry and a single use. On the development build the approval card withholds Allow until you have scrolled through the whole request.',
    sources: ['docs/security.md', doc('terminal/notifications.md')],
    claim: 'security-approvals',
  },
  {
    id: 'programs-in-panes',
    title: 'Programs inside a pane.',
    body: 'Without a token, a program running inside a pane gets read and input access to its own pane only. Inside a managed job it gets read only (development build).',
    sources: [doc('configure/security.md')],
    claim: 'security-programs-in-panes',
  },
  {
    id: 'untrusted-output',
    title: 'Untrusted terminal output.',
    body: 'Titles, OSC 7 and OSC 8 are length-capped and control-free. Twelve hostile streams are tested. OSC 52 clipboard writes are off by default. `file://` links never open, they are only revealed.',
    sources: ['docs/security.md', 'docs/compat.md'],
  },
  {
    id: 'git-reads',
    title: 'Git reads run nothing the repository defines.',
    body: 'No hooks, filters, fsmonitor or credential helpers.',
    sources: ['docs/security.md'],
  },
  {
    id: 'ssh',
    title: 'SSH.',
    body: 'BatchMode. Never trusts a host key for you. Agent forwarding is off unless you opt in. Saved SSH hosts are experimental.',
    sources: ['docs/security.md', doc('terminal/connecting-machines.md')],
  },
  {
    id: 'privacy',
    title: 'Privacy.',
    body: 'No telemetry and no analytics. The only network call Seyal makes by itself is the update check, and only when you ask for it or turn on `update.auto_check` (off by default; then at most once a day). It is one HTTPS GET of the latest-release document at `update.release_source`, or the project\'s GitHub address when empty, with a generic User-Agent and no other identifier. Other network traffic happens only when an action you or an agent calls asks for it. Config lives in `~/.config/seyal/config.toml` and state in `~/.local/state/seyal-next`. This describes the Seyal app, not this website.',
    sources: ['docs/security.md', doc('help/support.md')],
  },
  {
    id: 'not-provided',
    title: 'What it does not do.',
    body: 'It does not sandbox spawned processes, it does not isolate processes of the same user, and it does not redact secrets from terminal output.',
    sources: ['docs/security.md'],
  },
  {
    id: 'supply-chain',
    title: 'Supply chain.',
    body: '`make audit` checks advisories, licences, sources, secrets and unsafe code. The terminal engine is built from source pinned by commit and tree hash.',
    sources: ['docs/status.md', 'docs/security.md'],
  },
];

/** Disclosure policy, from SECURITY.md. The numbers are the ones that file states. */
export const DISCLOSURE = {
  policyPath: 'SECURITY.md',
  reportUrl: 'https://github.com/seyal-org/seyal/security/advisories/new',
  lines: [
    'Report vulnerabilities privately, never in a public issue or pull request.',
    'Use private vulnerability reporting when the form is available.',
    'If the form is unavailable, contact a maintainer privately. You can open a public issue asking for a private reporting channel; leave vulnerability details and logs out of it.',
    'The maintainers acknowledge within 7 days, triage within 14 days, and fix or document a mitigation before public disclosure.',
  ],
} as const;
