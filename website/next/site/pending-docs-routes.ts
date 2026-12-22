// Internal links from /features/ to pages that a later slice builds. tests/features.test.ts fails when a feature links to
// a route that neither exists (site/nav.ts PAGES) nor is listed here, so a typo cannot hide behind "not built yet".
// Remove the entry when slice 7 (docs) lands. Slice 6 has the same idea in its own file; the integration pass merges them.

export type PendingRoute = { readonly prefix: string; readonly reason: string };

export const PENDING_DOCS_ROUTES: readonly PendingRoute[] = [{ prefix: '/docs/', reason: 'slice 7: docs and blog pipeline' }];
