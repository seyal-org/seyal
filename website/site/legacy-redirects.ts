// Every Starlight docs URL moved below /docs/. The list is derived from the sidebar (one entry per docs
// page), so a page cannot be forgotten; a test compares it with the files on disk. `site/policy.ts`
// appends it to REDIRECTS, and every host emitter and the meta-refresh stubs read it from there.
import { DOCS_SIDEBAR, docsPath, legacyPath } from './docs-nav.ts';

export type LegacyRedirect = { readonly from: string; readonly to: string; readonly status: 301 };

/** The old docs home `/` is the marketing home now, so it has no redirect; the docs home is /docs/. */
export const LEGACY_DOCS_REDIRECTS: readonly LegacyRedirect[] = DOCS_SIDEBAR.flatMap((g) => g.items).map((slug) => ({
  from: legacyPath(slug),
  to: docsPath(slug),
  status: 301 as const,
}));
