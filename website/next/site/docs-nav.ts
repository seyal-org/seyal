// The docs sidebar: same groups and order as the Starlight sidebar in website/astro.config.mjs (which this
// replaces at cutover). Slugs are page ids below website/src/content/docs without the extension; the docs
// home is the empty slug ''. A test fails when a docs file is missing here or an entry has no file.
// Kept apart from site/nav.ts so the title bar, footer and palette (every route) do not carry it.

export type DocsGroup = { readonly label: string; readonly items: readonly string[]; /** Shown instead of `label` when the same words head another list (the Start here shortcuts). */ readonly display?: string };

export const DOCS_HOME = '';

export const DOCS_SIDEBAR: readonly DocsGroup[] = [
  { label: 'Start here', display: 'Start', items: ['start/overview', 'start/install', 'start/quick-start', 'start/concepts', 'start/keyboard'] },
  {
    label: 'Use Seyal',
    items: [
      'terminal/workflows',
      'terminal/layout',
      'terminal/test-in-a-worktree',
      'terminal/git-review',
      'terminal/tasks',
      'terminal/notifications',
      'terminal/menu-bar',
      'terminal/session-state',
      'terminal/connecting-machines',
      'terminal/browser',
    ],
  },
  {
    label: 'Agents',
    items: ['agents', 'agents/coordination', 'agents/side-by-side', 'agents/automation', 'agents/integrations', 'agents/configuration', 'agents/agent-guide'],
  },
  {
    label: 'Configure',
    items: ['configure/customize', 'configure/configuration', 'configure/config-reference', 'configure/security', 'configure/plugins', 'configure/marketplace'],
  },
  { label: 'Reference', items: ['reference/cli', 'reference/socket-api', 'reference/mcp', 'reference/headless', 'reference/jobs'] },
  { label: 'Build for Seyal', items: ['build/agent-reporting'] },
  { label: 'Help', items: ['help/troubleshooting', 'help/release-status', 'help/platforms', 'help/updates', 'help/support'] },
];

/**
 * Pages offered first, above the groups (adapted from the approved docs mockup to the real pages):
 * a new reader's route from install to a first task, then the two reference pages scripts need.
 */
export const START_HERE: readonly string[] = [
  'start/quick-start',
  'start/install',
  'start/concepts',
  'start/keyboard',
  'terminal/session-state',
  'terminal/notifications',
  'agents',
  'agents/side-by-side',
  'terminal/git-review',
  'reference/cli',
  'reference/mcp',
  'help/release-status',
];

/** Reading order: the home page, then every sidebar entry. Previous and next links follow it. */
export const DOCS_ORDER: readonly string[] = [DOCS_HOME, ...DOCS_SIDEBAR.flatMap((g) => g.items)];

export const groupOf = (slug: string): DocsGroup | undefined => DOCS_SIDEBAR.find((g) => g.items.includes(slug));

/** Site path of a docs page, with trailing slash and no base path. */
export const docsPath = (slug: string): string => (slug === DOCS_HOME ? '/docs/' : `/docs/${slug}/`);

/** The path the page had on the Starlight site; legacy links and raw twins still use it. */
export const legacyPath = (slug: string): string => (slug === DOCS_HOME ? '/' : `/${slug}/`);

/** Raw Markdown twin path, unchanged from the Starlight site (`/raw/index.md` for the docs home). */
export const rawPath = (slug: string): string => `/raw/${slug === DOCS_HOME ? 'index' : slug}.md`;

export function neighbours(slug: string): { prev: string | undefined; next: string | undefined } {
  const i = DOCS_ORDER.indexOf(slug);
  return { prev: i > 0 ? DOCS_ORDER[i - 1] : undefined, next: i >= 0 ? DOCS_ORDER[i + 1] : undefined };
}
