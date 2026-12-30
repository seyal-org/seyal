// Navigation and page registry. The title bar, footer, palette and 404 page all read this module;
// nothing else lists site pages (see website/README.md).
// Internal hrefs always end in '/' (trailingSlash export); `next/link` adds the base path.

export const REPO_URL = 'https://github.com/seyal-org/seyal';
/** Issue forms (.github/ISSUE_TEMPLATE) and the public question board. */
export const REPORT_URL = `${REPO_URL}/issues/new/choose`;
export const DISCUSSIONS_URL = `${REPO_URL}/discussions`;
export const LICENSE_URL = `${REPO_URL}/blob/main/LICENSE`;


export type NavLink = { readonly label: string; readonly href: string };

/** Primary links in the title bar, in display order. */
export const PRIMARY_NAV: readonly NavLink[] = [
  { label: 'Features', href: '/features/' },
  { label: 'Docs', href: '/docs/' },
  { label: 'Blog', href: '/blog/' },
  { label: 'Download', href: '/download/' },
];

export type FooterLink = NavLink & { readonly external?: true };

/** CONTENT.md sitemap footer: Docs, Release status, Security, Privacy, Changelog, GitHub, License; plus Blog, FAQ and About. */
export const FOOTER_NAV: readonly FooterLink[] = [
  { label: 'Docs', href: '/docs/' },
  { label: 'Release status', href: '/docs/help/release-status/' },
  { label: 'Blog', href: '/blog/' },
  { label: 'Security', href: '/security/' },
  { label: 'Privacy', href: '/privacy/' },
  { label: 'Changelog', href: '/changelog/' },
  { label: 'FAQ', href: '/faq/' },
  { label: 'About', href: '/about/' },
  { label: 'For agents', href: '/docs/agents/agent-guide/' },
  { label: 'Report a problem', href: REPORT_URL, external: true },
  { label: 'GitHub', href: REPO_URL, external: true },
  { label: 'License (Apache-2.0)', href: LICENSE_URL, external: true },
];

export type PageEntry = {
  readonly title: string;
  readonly href: string;
  /** Extra search terms, lower case. */
  readonly keywords: readonly string[];
  /** Listed when the palette query is empty. */
  readonly featured: boolean;
};

/** Every page the palette can jump to. The docs slice adds docs pages through a search source, not here. */
export const PAGES: readonly PageEntry[] = [
  { title: 'Home', href: '/', keywords: ['start', 'overview'], featured: true },
  { title: 'Features', href: '/features/', keywords: ['attention', 'persistence', 'actions'], featured: true },
  { title: 'Docs', href: '/docs/', keywords: ['documentation', 'guide', 'reference'], featured: true },
  { title: 'Download', href: '/download/', keywords: ['install', 'release'], featured: true },
  { title: 'Release status', href: '/docs/help/release-status/', keywords: ['build', 'verified', 'preview'], featured: true },
  { title: 'Security', href: '/security/', keywords: ['privacy', 'sandbox', 'tokens'], featured: true },
  { title: 'Changelog', href: '/changelog/', keywords: ['releases', 'tags', 'notes'], featured: false },
  { title: 'Blog', href: '/blog/', keywords: ['posts', 'engineering'], featured: false },
  { title: 'FAQ', href: '/faq/', keywords: ['questions'], featured: false },
  { title: 'Privacy', href: '/privacy/', keywords: ['analytics', 'cookies', 'data', 'telemetry'], featured: false },
  { title: 'About', href: '/about/', keywords: ['open source', 'license', 'contributing'], featured: false },
  { title: 'For agents', href: '/docs/agents/agent-guide/', keywords: ['llms.txt', 'markdown', 'raw', 'assistant'], featured: false },
];

/** True when `pathname` is `href` or lives below it (the home link only matches exactly). */
export function isCurrent(pathname: string, href: string): boolean {
  if (href === '/') return pathname === '/';
  return pathname === href || pathname.startsWith(href);
}
