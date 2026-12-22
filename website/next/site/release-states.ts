import type { ReleaseState } from './releases-schema.ts';

// The one hand-kept fact about releases: which tags are public, and which are not. Git cannot say
// whether a tag has a public GitHub release, so the build script never infers it. A tag missing from
// this table is treated as `tag-only` (not downloadable), which is the safe reading.
//
// Checked 2026-12-22 against `gh release list` and docs/start/install.md and help/release-status.md:
//   - no public release exists; v2026.12.16 was withdrawn; v2026.12.21 and v2026.12.22 are draft GitHub
//     releases visible to contributors only; the others are Git tags with no release;
//   - beta and stable are gated by issue #26 (signing, notarization, provenance).
// To publish a release: change its state here to 'beta' or 'stable' (optionally add its public notes in
// `site/release-notes.ts`), in the same PR that updates the install docs.
export const RELEASE_STATE_BY_TAG: Readonly<Record<string, ReleaseState>> = {
  'v2026.12.15': 'tag-only',
  'v2026.12.16': 'withdrawn',
  'v2026.12.17': 'tag-only',
  'v2026.12.21': 'draft',
  'v2026.12.22': 'draft',
};

/** User-facing lines for PUBLIC releases only (copied from the published GitHub release). Empty today. */
export const PUBLIC_RELEASE_NOTES: Readonly<Record<string, readonly string[]>> = {};
