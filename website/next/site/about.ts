// About page data. Facts come from README.md, docs/status.md and docs/adr/.
//
// NAME ORIGIN (owner-stated, pending native-speaker review): "seyal" is Tamil for "action"; the owner
// also quotes the saying "Ulagin talaiserantha sol athu seyal" (the romanisation and its translation,
// roughly "do instead of talking", still need a native Tamil reader to confirm). The Tamil script
// spelling below and the saying are NOT confirmed. The page therefore only claims "Tamil for action"
// plus the owner's plain-language reading, and does not print the saying. Review before launch
// (PRODUCTION-PLAN open question 2).
export const NAME_ORIGIN = {
  romanised: 'seyal',
  tamil: 'செயல்',
  meaning: 'action',
  reading: 'The name is a reminder to do the work instead of talking about it.',
} as const;

export const BUILT_WITH = [
  {
    title: 'How it is built',
    body: 'Written in Rust: two packages, `seyal-core` (headless: `seyald`, `seyalctl`, `seyal-mcp`) and `seyal-term` (the window), plus `seyal-protocol`, `seyal-client` and `seyal-browser`.',
    sources: ['README.md'],
  },
  {
    title: 'Stack',
    body: 'wgpu, winit, AccessKit and libghostty-vt as the terminal engine.',
    sources: ['docs/status.md', 'docs/adr/0001-renderer.md'],
  },
  {
    title: 'Decisions',
    body: 'Architecture decisions are written down as ADRs in `docs/adr/`.',
    sources: ['docs/adr/0001-renderer.md'],
  },
] as const;

export const PRINCIPLES = [
  { title: 'Native terminal workspace', body: 'A GPU-rendered terminal interface with tabs and panes.' },
  {
    title: 'Persistent sessions',
    body: 'A service owns shell execution, not the window. Closing the window does not stop running shells; a service restart has different recovery behaviour, documented.',
  },
  {
    title: 'Automation when needed',
    body: 'A headless runtime, command-line control and MCP integration for supported workflows. Coding agents are optional, not a requirement.',
  },
  {
    title: 'Open architecture',
    body: 'Rust components with documented boundaries, stated security limits and test coverage.',
  },
] as const;

export const PRINCIPLES_SOURCE = 'README.md';
export const ABOUT_SOURCES = ['README.md', 'LICENSE', 'docs/status.md', 'AGENTS.md', 'docs/engineering.md'] as const;
