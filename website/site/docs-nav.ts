// The docs sidebar: same groups and order as the Starlight sidebar in website/astro.config.mjs (which this
// replaces at cutover). Slugs are page ids below website/src/content/docs without the extension; the docs
// home is the empty slug ''. A test fails when a docs file is missing here or an entry has no file.
// Kept apart from site/nav.ts so the title bar, footer and palette (every route) do not carry it.

export type DocsGroup = { readonly label: string; readonly items: readonly string[]; /** Heading in llms.txt, which has no "here". */ readonly display?: string };

export const DOCS_HOME = '';

export const DOCS_SIDEBAR: readonly DocsGroup[] = [
  { label: 'Start here', display: 'Start', items: ['start/overview', 'start/install', 'start/quick-start', 'start/concepts', 'start/keyboard'] },
  {
    label: 'Use Seyal',
    items: [
      'terminal/workflows',
      'terminal/layout',
      'terminal/terminal-output',
      'terminal/test-in-a-worktree',
      'terminal/git-review',
      'terminal/tasks',
      'terminal/notifications',
      'terminal/menu-bar',
      'terminal/session-state',
      'terminal/connecting-machines',
      'terminal/kubernetes',
      'terminal/browser',
    ],
  },
  {
    label: 'Agents',
    items: ['agents', 'agents/coordination', 'agents/side-by-side', 'agents/automation', 'agents/usage', 'agents/integrations', 'agents/configuration', 'agents/agent-guide'],
  },
  {
    label: 'Configure',
    items: ['configure/customize', 'configure/configuration', 'configure/config-reference', 'configure/security', 'configure/plugins', 'configure/marketplace', 'configure/packs'],
  },
  { label: 'Reference', items: ['reference/cli', 'reference/socket-api', 'reference/mcp', 'reference/headless', 'reference/jobs', 'reference/actions'] },
  { label: 'Build for Seyal', items: ['build/agent-reporting'] },
  { label: 'Help', items: ['help/troubleshooting', 'help/release-status', 'help/platforms', 'help/updates', 'help/support'] },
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

/**
 * The sidebar's own, shorter wording for pages whose full title is too long for a 250 px rail or repeats a neighbour.
 * The page keeps its full title everywhere else (heading, breadcrumb, search, previous and next).
 */
const NAV_LABEL: Readonly<Record<string, string>> = {
  agents: 'Agents overview',
  'agents/configuration': 'Agent settings',
  'agents/side-by-side': 'Two agents side by side',
  'build/agent-reporting': 'Add support to an agent',
  'configure/customize': 'Customize',
  'terminal/git-review': 'Diffs and checkpoints',
  'terminal/menu-bar': 'Menu bar',
  'terminal/notifications': 'Notifications',
  'terminal/session-state': 'Session and restore',
  'terminal/terminal-output': 'Terminal output',
  'terminal/test-in-a-worktree': 'Test in a worktree',
};

/** The label for a docs page in the sidebar: its short wording when it has one, otherwise its title. */
export const navLabel = (slug: string, title: string): string => NAV_LABEL[slug] ?? title;
