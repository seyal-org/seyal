import { RELEASE_TABLE, parseStateTable, type StateTable } from './release-states.ts';
import { DATE_TAG_PATTERN, TAG_PATTERN, compareReleaseOrder, parseReleases, type Release, type ReleasesData } from './releases-schema.ts';

// Builds the release data from what Git reports. Pure: scripts/make-releases.mjs supplies the Git reader,
// tests supply fakes. The output depends only on the tags, their commits and the committed state table,
// never on the clock, so two builds with the same evidence give the same bytes.
//
// The table and Git must agree. A listed tag that Git lacks usually means a shallow clone (tags not
// fetched), which would silently drop releases from the page; a Git tag the table lacks would be shown
// without anyone having stated whether it is public. Both stop the build. `allowShallow` skips the first
// check for local scratch builds (RELEASES_ALLOW_SHALLOW=1). `allowUnlisted` lets the second pass with a warning and
// leaves the tag out; the script sets it outside CI, because a developer's clone can hold local-only tags that were
// never pushed. Unlisted SemVer tags need independent publication evidence and are omitted until
// the deployment supplies it. This allows the same commit to pass CI immediately before and after publishing.

export type GitReader = {
  /** Every tag name, any order. Empty when Git or the tags are missing. */
  tags(): string[];
  /** Short commit id and commit date (YYYY-MM-DD) of the commit a tag points to, or null. */
  tagInfo(tag: string): { commit: string; date: string } | null;
  /** Short id of HEAD, or null. */
  head(): string | null;
};

export function buildReleasesData(
  git: GitReader,
  rawTable: StateTable = RELEASE_TABLE,
  options: { allowShallow?: boolean; allowUnlisted?: boolean; deployTag?: string } = {},
): ReleasesData {
  const table = parseStateTable(rawTable);
  const gitTags = new Set(git.tags().filter((t) => TAG_PATTERN.test(t)));
  const unlisted = [...gitTags].filter((t) => DATE_TAG_PATTERN.test(t) && !(t in table));
  if (unlisted.length > 0 && options.allowUnlisted) {
    console.warn(`make-releases: ignoring local tag(s) not in site/release-states.ts: ${unlisted.sort().join(', ')}`);
  } else if (unlisted.length > 0) {
    throw new Error(`release tag(s) not in site/release-states.ts: ${unlisted.sort().join(', ')}. State whether each is public.`);
  }
  const missing = Object.keys(table).filter((t) => !gitTags.has(t));
  if (missing.length > 0 && !options.allowShallow) {
    throw new Error(
      `tag(s) in site/release-states.ts but not in Git: ${missing.sort().join(', ')}. Fetch tags (git fetch --tags, or fetch-depth: 0) ` +
        'or set RELEASES_ALLOW_SHALLOW=1 for a local scratch build.',
    );
  }
  const releases: Release[] = [];
  for (const tag of gitTags) {
    const entry = table[tag];
    if (!entry) continue;
    const info = git.tagInfo(tag);
    if (!info) throw new Error(`cannot resolve tag ${tag}`);
    releases.push({
      tag,
      date: info.date,
      commit: info.commit,
      state: entry.state,
      ...(entry.notes && entry.notes.length > 0 ? { notes: [...entry.notes] } : {}),
    });
  }
  releases.sort((a, b) => compareReleaseOrder(b, a));
  return parseReleases({
    schema: 1,
    buildCommit: git.head(),
    ...(options.deployTag ? { deployTag: options.deployTag } : {}),
    releases,
  });
}
