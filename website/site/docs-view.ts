// Pure helpers the docs routes use, kept out of the components so tests can cover them.
import { DOCS_HOME, DOCS_SIDEBAR, groupOf } from './docs-nav.ts';
import type { Heading } from './markdown.ts';

export type Crumb = { readonly label: string; readonly href?: string };

/** Docs › Section › Page (the home is just "Docs"). The section has no page of its own, so it carries no link. */
export function docsCrumbs(slug: string, title: string): Crumb[] {
  if (slug === DOCS_HOME) return [{ label: 'Docs' }];
  const group = groupOf(slug);
  return [{ label: 'Docs', href: '/docs/' }, ...(group ? [{ label: group.display ?? group.label }] : []), { label: title }];
}

/** Outline entries for "On this page": h2 and h3 only. */
export const tocOf = (headings: readonly Heading[]): Heading[] => headings.filter((h) => h.depth <= 3);

export const sidebarGroups = DOCS_SIDEBAR;

/** GitHub edit URL for a repository path. */
export const editUrl = (repoUrl: string, source: string): string => `${repoUrl}/edit/main/${source}`;

/** "22 December 2026" from an ISO date or timestamp, in UTC so the build machine's zone cannot change it. */
export function formatDate(iso: string): string {
  return new Date(iso).toLocaleDateString('en-GB', { day: 'numeric', month: 'long', year: 'numeric', timeZone: 'UTC' });
}
