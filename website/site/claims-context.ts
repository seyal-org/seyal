// The context the claims rules run in at build time (Node only).
import type { ClaimsContext } from './claims-check.ts';
import { DOCS_RELEASE, DOCS_ROOT } from './docs-source.ts';
import { RELEASES } from './releases.ts';
import { isPublic } from './releases-schema.ts';

/** Tag of the newest public release (beta or stable), or null while there is none: the pin a `shipped` claim must equal. */
export const releasePinTag = (): string | null => RELEASES.releases.find(isPublic)?.tag ?? null;

export const claimsContext = (): ClaimsContext => ({
  docsRoot: DOCS_ROOT,
  pinTag: releasePinTag(),
  docsRelease: DOCS_RELEASE,
});
