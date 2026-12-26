import { z } from 'zod';
import { RELEASE_STATES, TAG_PATTERN, type ReleaseState } from './releases-schema.ts';

// The one hand-kept fact about releases: which tags are public, and which are not. Git cannot say
// whether a tag has a public GitHub release, so the build script never infers it. The build fails when a
// `v*` tag is missing here (add it) and when a tag listed here is missing from Git (a shallow clone: fetch
// tags, or set RELEASES_ALLOW_SHALLOW=1 for a local scratch build only).
//
// Checked 2026-12-26 against the GitHub release pages: v0.0.1-beta.1 through v0.0.1-beta.3 are
// published prereleases. The older v2026.12.21 and v2026.12.22 releases remain drafts.
// v2026.12.16 was withdrawn; its tag, with v2026.12.15, is no longer on GitHub, so neither
// appears here. Issue #26 still tracks signing, notarization and provenance limits.
// To publish a release, change its state to 'beta' or 'stable' AND add `evidence` (its public release page
// and the date you checked it) in the same PR that updates the install docs. The schema refuses a public
// state without evidence, and public notes without a public state.

const REPO_RELEASES = 'https://github.com/seyal-org/seyal/releases/tag/';

export const stateEntrySchema = z
  .strictObject({
    state: z.enum(RELEASE_STATES),
    evidence: z.strictObject({ url: z.url(), checked: z.string().regex(/^\d{4}-\d{2}-\d{2}$/) }).optional(),
    /** User-facing lines copied from the PUBLISHED release. Never for drafts (draft notes are not public). */
    notes: z.array(z.string().min(1).max(280)).max(8).optional(),
  })
  .refine((e) => (e.state !== 'beta' && e.state !== 'stable') || e.evidence !== undefined, {
    message: 'a public state needs evidence {url, checked}',
    path: ['evidence'],
  })
  .refine((e) => e.notes === undefined || e.state === 'beta' || e.state === 'stable', {
    message: 'only public releases may carry notes',
    path: ['notes'],
  });

export type StateEntry = z.infer<typeof stateEntrySchema>;
export type StateTable = Readonly<Record<string, StateEntry>>;

/** Validates a state table; a public entry must cite the release page of its own tag. */
export function parseStateTable(raw: unknown): StateTable {
  const table = z.record(z.string().regex(TAG_PATTERN), stateEntrySchema).parse(raw);
  for (const [tag, e] of Object.entries(table)) {
    if (e.evidence && e.evidence.url !== `${REPO_RELEASES}${tag}`) {
      throw new Error(`${tag}: evidence url must be ${REPO_RELEASES}${tag}`);
    }
  }
  return table;
}

const s = (state: ReleaseState): StateEntry => ({ state });

export const RELEASE_TABLE: StateTable = parseStateTable({
  'v2026.12.17': s('tag-only'),
  'v2026.12.21': s('draft'),
  'v2026.12.22': s('draft'),
  'v0.0.1-beta.1': {
    state: 'beta',
    evidence: { url: `${REPO_RELEASES}v0.0.1-beta.1`, checked: '2026-12-26' },
  },
  'v0.0.1-beta.2': {
    state: 'beta',
    evidence: { url: `${REPO_RELEASES}v0.0.1-beta.2`, checked: '2026-12-26' },
  },
  'v0.0.1-beta.3': {
    state: 'beta',
    evidence: { url: `${REPO_RELEASES}v0.0.1-beta.3`, checked: '2026-12-26' },
  },
});
