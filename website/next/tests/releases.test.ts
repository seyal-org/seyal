import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { buildReleasesData, type GitReader } from '@site/releases-build.ts';
import { RELEASE_STATE_BY_TAG } from '@site/release-states.ts';
import {
  deriveDownloadState,
  describeBuild,
  parseReleases,
  type Release,
  type ReleaseState,
} from '@site/releases-schema.ts';

const rel = (tag: string, state: ReleaseState, extra: Partial<Release> = {}): Release => ({
  tag,
  date: '2026-12-01',
  commit: 'abc123456',
  state,
  ...extra,
});

describe('deriveDownloadState', () => {
  it('is no-public-release without data', () => {
    expect(deriveDownloadState([])).toBe('no-public-release');
  });
  it('ignores tag-only, draft and withdrawn entries', () => {
    expect(
      deriveDownloadState([rel('v2026.12.22', 'draft'), rel('v2026.12.17', 'tag-only'), rel('v2026.12.16', 'withdrawn')]),
    ).toBe('no-public-release');
  });
  it('is preview-available for a public beta', () => {
    expect(deriveDownloadState([rel('v2026.12.30', 'beta'), rel('v2026.12.22', 'draft')])).toBe('preview-available');
  });
  it('is stable when a stable release is public, beta or not', () => {
    expect(deriveDownloadState([rel('v2027.01.10', 'stable')])).toBe('stable');
    expect(deriveDownloadState([rel('v2027.01.10', 'stable'), rel('v2026.12.30', 'beta')])).toBe('stable');
  });
  it('does not count a withdrawn stable', () => {
    expect(deriveDownloadState([rel('v2027.01.10', 'withdrawn')])).toBe('no-public-release');
  });
});

describe('schema', () => {
  const ok = { schema: 1, buildCommit: 'abc123456', releases: [rel('v2026.12.22', 'draft')] };
  it('accepts valid data and rejects malformed data', () => {
    expect(parseReleases(ok).releases).toHaveLength(1);
    expect(() => parseReleases({ ...ok, extra: 1 })).toThrow();
    expect(() => parseReleases({ ...ok, releases: [rel('2026.12.22', 'draft')] })).toThrow();
    expect(() => parseReleases({ ...ok, releases: [rel('v2026.12.22', 'public' as ReleaseState)] })).toThrow();
    expect(() => parseReleases({ ...ok, releases: [rel('v2026.12.22', 'draft'), rel('v2026.12.22', 'draft')] })).toThrow();
    expect(() => parseReleases({ ...ok, releases: [rel('v2026.12.16', 'draft'), rel('v2026.12.22', 'draft')] })).toThrow(/newest/);
  });
  it('allows notes only on public releases', () => {
    expect(() => parseReleases({ ...ok, releases: [rel('v2026.12.22', 'draft', { notes: ['x'] })] })).toThrow(/public/);
    expect(parseReleases({ ...ok, releases: [rel('v2026.12.22', 'beta', { notes: ['x'] })] }).releases[0]?.notes).toEqual(['x']);
  });
});

describe('describeBuild', () => {
  it('names the development build while nothing is public', () => {
    expect(describeBuild(parseReleases({ schema: 1, buildCommit: 'abc123456', releases: [rel('v2026.12.22', 'draft')] }))).toEqual({
      label: 'main @ abc123456',
      note: 'development build, not a public release',
    });
    expect(describeBuild(parseReleases({ schema: 1, buildCommit: null, releases: [] })).label).toBe('main');
  });
  it('names the tag of a public release', () => {
    const d = parseReleases({ schema: 1, buildCommit: 'abc123456', releases: [rel('v2027.01.10', 'stable'), rel('v2026.12.22', 'draft')] });
    expect(describeBuild(d)).toEqual({ label: 'v2027.01.10', note: 'public release' });
  });
});

function fakeGit(tags: Record<string, { commit: string; date: string }>, head: string | null = 'deadbeef1'): GitReader {
  return { tags: () => Object.keys(tags), tagInfo: (t) => tags[t] ?? null, head: () => head };
}

describe('buildReleasesData', () => {
  const info = { commit: 'aaaaaaaaa', date: '2026-12-01' };
  it('works without tags: empty list, no public release', () => {
    const d = buildReleasesData(fakeGit({}, null));
    expect(d).toEqual({ schema: 1, buildCommit: null, releases: [] });
    expect(deriveDownloadState(d.releases)).toBe('no-public-release');
  });
  it('sorts newest first, ignores non-release tags and defaults unknown tags to tag-only', () => {
    const d = buildReleasesData(
      fakeGit({ 'v2026.12.16': info, 'v2026.12.22': info, latest: info, 'v1': info, 'v2026.12.30': info }),
      { 'v2026.12.16': 'withdrawn', 'v2026.12.22': 'draft' },
    );
    expect(d.releases.map((r) => [r.tag, r.state])).toEqual([
      ['v2026.12.30', 'tag-only'],
      ['v2026.12.22', 'draft'],
      ['v2026.12.16', 'withdrawn'],
    ]);
  });
  it('never makes a release public from a tag alone', () => {
    expect(deriveDownloadState(buildReleasesData(fakeGit({ 'v2026.12.30': info })).releases)).toBe('no-public-release');
  });
  it('drops notes that belong to a non-public tag and keeps public ones', () => {
    const d = buildReleasesData(fakeGit({ 'v2026.12.22': info, 'v2027.01.10': info }), { 'v2026.12.22': 'draft', 'v2027.01.10': 'beta' }, {
      'v2026.12.22': ['secret draft line'],
      'v2027.01.10': ['public line'],
    });
    expect(d.releases.find((r) => r.tag === 'v2026.12.22')?.notes).toBeUndefined();
    expect(d.releases.find((r) => r.tag === 'v2027.01.10')?.notes).toEqual(['public line']);
  });
  it('skips a tag Git cannot resolve', () => {
    expect(buildReleasesData({ tags: () => ['v2026.12.22'], tagInfo: () => null, head: () => null }).releases).toEqual([]);
  });
  it('is deterministic', () => {
    const g = fakeGit({ 'v2026.12.16': info, 'v2026.12.22': info });
    expect(JSON.stringify(buildReleasesData(g))).toBe(JSON.stringify(buildReleasesData(g)));
  });
});

describe('committed state table', () => {
  it('lists no public release today (no beta or stable until #26 closes)', () => {
    expect(Object.values(RELEASE_STATE_BY_TAG).filter((s) => s === 'beta' || s === 'stable')).toEqual([]);
  });
});

describe('make-releases script', () => {
  it('writes valid, identical output twice and survives a directory with no Git history', () => {
    const dir = mkdtempSync(join(tmpdir(), 'rel-'));
    const a = join(dir, 'a.json');
    const b = join(dir, 'b.json');
    for (const f of [a, b]) execFileSync('node', ['scripts/make-releases.mjs', '--out', f], { stdio: 'ignore' });
    expect(readFileSync(a, 'utf8')).toBe(readFileSync(b, 'utf8'));
    expect(() => parseReleases(JSON.parse(readFileSync(a, 'utf8')))).not.toThrow();
  });
});
