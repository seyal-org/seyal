import { z } from 'zod';

// Release data: the shape of site/generated/releases.json (written by scripts/make-releases.mjs), the
// Download state machine and the build description in the footer. Pure and framework free, so the
// build script, the pages and the tests all use this one module. Erasable TypeScript only: Node runs it.

export const DATE_TAG_PATTERN = /^v\d{4}\.\d{2}\.\d{2}$/;
export const PUBLIC_TAG_PATTERN = /^v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-beta\.(0|[1-9]\d*))?$/;
export const TAG_PATTERN = /^v(?:\d{4}\.\d{2}\.\d{2}|(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)(?:-beta\.(?:0|[1-9]\d*))?)$/;

/**
 * Where a tag stands. Only `beta` and `stable` are public and installable; every other state is a fact
 * about a tag that nobody can download. Git tags alone never make a release public.
 */
export const RELEASE_STATES = ['tag-only', 'draft', 'withdrawn', 'beta', 'stable'] as const;
export type ReleaseState = (typeof RELEASE_STATES)[number];

export type DownloadState = 'no-public-release' | 'prerelease-available' | 'stable';

const hex = /^[0-9a-f]{7,40}$/;

export const releaseSchema = z
  .strictObject({
    tag: z.string().regex(TAG_PATTERN),
    /** Commit date (YYYY-MM-DD) of the tagged commit. */
    date: z.string().regex(/^\d{4}-\d{2}-\d{2}$/),
    commit: z.string().regex(hex),
    state: z.enum(RELEASE_STATES),
    /** User-facing lines from a PUBLIC release's notes. Never set for drafts, withdrawn or tag-only entries. */
    notes: z.array(z.string().min(1).max(280)).max(8).optional(),
  })
  .refine((r) => r.notes === undefined || r.state === 'beta' || r.state === 'stable', {
    message: 'only public releases may carry release notes (draft notes are not public text)',
    path: ['notes'],
  });

export type Release = z.infer<typeof releaseSchema>;

const tagOrder = new Intl.Collator('en', { numeric: true });

/** Compare by commit date, then release order. A stable tag outranks its own beta on the same day. */
export function compareReleaseOrder(a: Release, b: Release): number {
  const date = a.date.localeCompare(b.date);
  if (date) return date;
  const betaSuffix = /-beta\.\d+$/;
  if (a.tag.replace(betaSuffix, '') === b.tag.replace(betaSuffix, '')) {
    const aBeta = betaSuffix.test(a.tag);
    const bBeta = betaSuffix.test(b.tag);
    if (aBeta !== bBeta) return aBeta ? -1 : 1;
  }
  return tagOrder.compare(a.tag, b.tag) || a.tag.localeCompare(b.tag);
}

export const releasesSchema = z
  .strictObject({
    schema: z.literal(1),
    /** The commit this site was built from, or null when Git was not available. */
    buildCommit: z.string().regex(hex).nullable(),
    /** The public release this deployment was made for. Only set by a deployment. */
    deployTag: z.string().regex(TAG_PATTERN).optional(),
    /** Newest tag first. */
    releases: z.array(releaseSchema),
  })
  .refine((d) => new Set(d.releases.map((r) => r.tag)).size === d.releases.length, { message: 'duplicate tag' })
  .refine((d) => d.releases.every((r, i, a) => i === 0 || compareReleaseOrder(a[i - 1] as Release, r) > 0), {
    message: 'releases must be sorted newest first',
  })
  .refine((d) => d.deployTag === undefined || d.releases.some((r) => r.tag === d.deployTag && isPublic(r)), {
    message: 'deployTag must be a listed public release',
  });

export type ReleasesData = z.infer<typeof releasesSchema>;

export function parseReleases(raw: unknown): ReleasesData {
  return releasesSchema.parse(raw);
}

export const isPublic = (r: Release): boolean => r.state === 'beta' || r.state === 'stable';

/** Newest public release in the given state, if any. */
export function latestIn(releases: readonly Release[], state: 'beta' | 'stable'): Release | undefined {
  return releases.find((r) => r.state === state);
}

/**
 * What the Download page may show. `stable` wins over `prerelease-available`; withdrawn, draft and tag-only
 * entries never count. With no data at all (no tags, no Git) the answer is `no-public-release`.
 */
export function deriveDownloadState(releases: readonly Release[]): DownloadState {
  if (latestIn(releases, 'stable')) return 'stable';
  if (latestIn(releases, 'beta')) return 'prerelease-available';
  return 'no-public-release';
}

export type BuildDescription = { readonly label: string; readonly note: string };

/** The footer's "Describes build: ..." value: the deployed release, else the newest public one; otherwise it is the development build. */
export function describeBuild(data: ReleasesData): BuildDescription {
  const pub = data.releases.find((r) => r.tag === data.deployTag) ?? data.releases.find(isPublic);
  if (pub) return { label: pub.tag, note: 'public release' };
  const note = 'development build, not a public release';
  return { label: data.buildCommit ? `main @ ${data.buildCommit}` : 'main', note };
}
