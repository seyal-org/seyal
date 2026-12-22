// The context the claims rules run in at build time (Node only).
import type { ClaimsContext } from './claims-check.ts';
import { DOCS_RELEASE, DOCS_ROOT } from './docs-source.ts';
import { RELEASE_PIN } from './release-pin.ts';

export const claimsContext = (): ClaimsContext => ({
  docsRoot: DOCS_ROOT,
  pinTag: RELEASE_PIN.kind === 'release' ? RELEASE_PIN.tag : null,
  docsRelease: DOCS_RELEASE,
});
