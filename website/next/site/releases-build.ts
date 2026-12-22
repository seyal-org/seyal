import { PUBLIC_RELEASE_NOTES, RELEASE_STATE_BY_TAG } from './release-states.ts';
import { TAG_PATTERN, parseReleases, type Release, type ReleaseState, type ReleasesData } from './releases-schema.ts';

// Builds the release data from what Git reports. Pure: scripts/make-releases.mjs supplies the Git reader,
// tests supply fakes. The output depends only on the tags, their commits and the committed state table,
// never on the clock, so two builds of the same commit give the same bytes.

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
  states: Readonly<Record<string, ReleaseState>> = RELEASE_STATE_BY_TAG,
  notes: Readonly<Record<string, readonly string[]>> = PUBLIC_RELEASE_NOTES,
): ReleasesData {
  const releases: Release[] = [];
  for (const tag of [...new Set(git.tags())].filter((t) => TAG_PATTERN.test(t)).sort().reverse()) {
    const info = git.tagInfo(tag);
    if (!info) continue;
    const state = states[tag] ?? 'tag-only';
    const lines = notes[tag];
    releases.push({
      tag,
      date: info.date,
      commit: info.commit,
      state,
      ...(lines && lines.length > 0 && (state === 'beta' || state === 'stable') ? { notes: [...lines] } : {}),
    });
  }
  return parseReleases({ schema: 1, buildCommit: git.head(), releases });
}
