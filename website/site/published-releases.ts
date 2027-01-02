import { RELEASE_TABLE, parseStateTable, type StateEntry, type StateTable } from './release-states.ts';
import { DATE_TAG_PATTERN, PUBLIC_TAG_PATTERN } from './releases-schema.ts';

const RELEASE_URL = 'https://github.com/seyal-org/seyal/releases/tag/';

type ReleaseResponse = {
  tag_name?: unknown;
  html_url?: unknown;
  published_at?: unknown;
  draft?: unknown;
  prerelease?: unknown;
  assets?: unknown;
};

/** GitHub publication data can make a reachable SemVer tag public. A bare tag never does. */
export function publishedStateTable(
  response: unknown,
  reachableTags: ReadonlySet<string>,
  targetTag?: string,
  tracked: StateTable = RELEASE_TABLE,
): StateTable {
  if (!Array.isArray(response)) throw new Error('expected an array of GitHub releases');
  const published = new Map<string, { timestamp: number; entry: StateEntry }>();
  for (const release of response as ReleaseResponse[]) {
    const tag = release?.tag_name;
    if (typeof tag !== 'string' || DATE_TAG_PATTERN.test(tag) || !PUBLIC_TAG_PATTERN.test(tag)) continue;
    if (release.draft !== false || tracked[tag]?.state === 'withdrawn') continue;
    const beta = tag.includes('-beta.');
    const url = `${RELEASE_URL}${tag}`;
    const date = release.published_at;
    const timestamp = typeof date === 'string' ? Date.parse(date) : Number.NaN;
    const assets = Array.isArray(release.assets)
      ? release.assets.filter((asset) => asset?.state === 'uploaded' && asset.size > 0).map((asset) => asset.name)
      : [];
    if (
      release.html_url !== url || release.prerelease !== beta || !Number.isFinite(timestamp) ||
      typeof date !== 'string' || !/^\d{4}-\d{2}-\d{2}T/.test(date) ||
      !assets.includes(`Seyal-${tag.slice(1)}-darwin-arm64.app.zip`) || !assets.includes('SHA256SUMS') ||
      !assets.includes('seyal.rb')
    ) continue;
    if (published.has(tag)) throw new Error(`duplicate GitHub release for ${tag}`);
    const state = beta ? 'beta' : 'stable';
    published.set(tag, {
      timestamp,
      entry: {
        state,
        evidence: { url, checked: date.slice(0, 10) },
        ...(tracked[tag]?.state === state && tracked[tag]?.notes ? { notes: tracked[tag].notes } : {}),
      },
    });
  }

  const target = targetTag ? published.get(targetTag) : undefined;
  if (targetTag && (!target || !reachableTags.has(targetTag))) {
    throw new Error(`${targetTag} lacks a reachable published GitHub release with the expected assets`);
  }
  // A newer beta does not replace the stable release, so the latest stable tag stays deployable beside it. The checkout
  // must contain that beta: an older one (a re-run of an old release) would put an older site over the current one.
  const supersedes = ([tag, release]: [string, { timestamp: number; entry: StateEntry }]) =>
    target !== undefined && release.timestamp > target.timestamp &&
    (release.entry.state === 'stable' || target.entry.state === 'beta' || !reachableTags.has(tag));
  if ([...published].some(supersedes)) {
    throw new Error(`${targetTag} has been superseded by a newer public release`);
  }
  const table: Record<string, StateEntry> = Object.fromEntries(
    Object.entries(tracked).filter(([tag, entry]) =>
      DATE_TAG_PATTERN.test(tag) || (reachableTags.has(tag) && entry.state !== 'beta' && entry.state !== 'stable'),
    ),
  );
  for (const [tag, release] of published) {
    if (reachableTags.has(tag)) table[tag] = release.entry;
  }
  return parseStateTable(table);
}
