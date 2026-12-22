// Internal links to pages that a later slice builds. A page that links to a route which neither exists
// nor appears here fails tests/links.test.tsx, so a typo cannot hide behind "not built yet". This is the only
// such list; it is empty when every route exists, and `check-site-links` on `out/` (no --pending) is the final proof.

export type PendingRoute = { readonly prefix: string; readonly reason: string };

export const PENDING_ROUTES: readonly PendingRoute[] = [
  { prefix: '/docs/', reason: 'slice 7: docs and blog pipeline' },
  { prefix: '/blog/', reason: 'slice 7: docs and blog pipeline' },
];
