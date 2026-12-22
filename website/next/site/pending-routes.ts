// Internal links to pages that a later slice builds. A link in the Home sections to a route that neither exists
// nor appears here fails tests/links.test.ts, so a typo cannot hide behind "not built yet". Remove an entry when
// its slice lands (the test does not force this, so a merge never breaks on it).

export type PendingRoute = { readonly prefix: string; readonly reason: string };

export const PENDING_ROUTES: readonly PendingRoute[] = [
  { prefix: '/docs/', reason: 'slice 7: docs and blog pipeline' },
  { prefix: '/features/', reason: 'slice 5: features page' },
  { prefix: '/download/', reason: 'slice 6: download, changelog, security, FAQ, about' },
];

/** Routes that exist today. */
export const BUILT_ROUTES: readonly string[] = ['/'];

export function isKnownRoute(path: string): boolean {
  return BUILT_ROUTES.includes(path) || PENDING_ROUTES.some((r) => path.startsWith(r.prefix));
}
