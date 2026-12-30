import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { buildReleasesData, type GitReader } from '@site/releases-build.ts';
import { RELEASE_TABLE, parseStateTable } from '@site/release-states.ts';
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
  it('is prerelease-available for a public beta', () => {
    expect(deriveDownloadState([rel('v2026.12.30', 'beta'), rel('v2026.12.22', 'draft')])).toBe('prerelease-available');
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
  const entry = (state: ReleaseState) => ({ state });
  it('orders SemVer beta tags after older date tags by commit date', () => {
    const d = buildReleasesData(
      fakeGit({
        'v2026.12.22': { ...info, date: '2026-12-22' },
        'v0.0.1-beta.2': { ...info, date: '2026-12-25' },
      }),
      { 'v2026.12.22': entry('draft'), 'v0.0.1-beta.2': entry('tag-only') },
    );
    expect(d.releases.map((release) => release.tag)).toEqual(['v0.0.1-beta.2', 'v2026.12.22']);
  });
  it('orders beta.10 after beta.9 on the same commit date', () => {
    const d = buildReleasesData(
      fakeGit({ 'v0.0.1-beta.9': info, 'v0.0.1-beta.10': info }),
      { 'v0.0.1-beta.9': entry('tag-only'), 'v0.0.1-beta.10': entry('tag-only') },
    );
    expect(d.releases.map((release) => release.tag)).toEqual(['v0.0.1-beta.10', 'v0.0.1-beta.9']);
  });
  it('with no tags: fails (a shallow clone), unless scratch builds opt in', () => {
    expect(() => buildReleasesData(fakeGit({}, null))).toThrow(/not in Git/);
    const d = buildReleasesData(fakeGit({}, null), {}, {});
    expect(d).toEqual({ schema: 1, buildCommit: null, releases: [] });
    expect(deriveDownloadState(d.releases)).toBe('no-public-release');
  });
  it('fails when a listed tag is missing from Git, and allowShallow tolerates it', () => {
    const table = { 'v2026.12.16': entry('withdrawn'), 'v2026.12.22': entry('draft') };
    expect(() => buildReleasesData(fakeGit({ 'v2026.12.22': info }), table)).toThrow(/v2026\.12\.16/);
    const d = buildReleasesData(fakeGit({ 'v2026.12.22': info }), table, { allowShallow: true });
    expect(d.releases.map((x) => x.tag)).toEqual(['v2026.12.22']);
  });
  it('fails when a Git tag is missing from the table, even with allowShallow', () => {
    expect(() => buildReleasesData(fakeGit({ 'v2026.12.30': info }), {}, { allowShallow: true })).toThrow(/not in site\/release-states/);
  });
  it('allowUnlisted leaves a local-only tag out instead of failing (a developer clone, never CI)', () => {
    const table = { 'v2026.12.22': entry('draft') };
    const d = buildReleasesData(fakeGit({ 'v2026.12.22': info, 'v2026.12.30': info }), table, { allowUnlisted: true });
    expect(d.releases.map((x) => x.tag)).toEqual(['v2026.12.22']);
  });
  it('sorts newest first and ignores non-release tags', () => {
    const d = buildReleasesData(
      fakeGit({ 'v2026.12.16': info, 'v2026.12.22': info, latest: info, v1: info, 'v2026.12.30': info }),
      { 'v2026.12.16': entry('withdrawn'), 'v2026.12.22': entry('draft'), 'v2026.12.30': entry('tag-only') },
    );
    expect(d.releases.map((r) => [r.tag, r.state])).toEqual([
      ['v2026.12.30', 'tag-only'],
      ['v2026.12.22', 'draft'],
      ['v2026.12.16', 'withdrawn'],
    ]);
  });
  it('orders a stable release ahead of its beta when both tags share a commit date', () => {
    const stable = 'v1.0.0';
    const beta = 'v1.0.0-beta.1';
    const publicEntry = (tag: string, state: 'stable' | 'beta') => ({
      state,
      evidence: { url: `https://github.com/seyal-org/seyal/releases/tag/${tag}`, checked: '2026-12-26' },
    });
    const d = buildReleasesData(fakeGit({ [beta]: info, [stable]: info }), {
      [beta]: publicEntry(beta, 'beta'),
      [stable]: publicEntry(stable, 'stable'),
    });
    expect(d.releases.map((release) => release.tag)).toEqual([stable, beta]);
    expect(describeBuild(d).label).toBe(stable);
  });
  it('is not public unless the table says so with evidence', () => {
    expect(deriveDownloadState(buildReleasesData(fakeGit({ 'v2026.12.30': info }), { 'v2026.12.30': entry('tag-only') }).releases)).toBe(
      'no-public-release',
    );
  });
  it('carries notes of public releases only', () => {
    const ev = { url: 'https://github.com/seyal-org/seyal/releases/tag/v2027.01.10', checked: '2027-01-10' };
    const d = buildReleasesData(fakeGit({ 'v2027.01.10': info }), { 'v2027.01.10': { state: 'beta', evidence: ev, notes: ['public line'] } });
    expect(d.releases[0]?.notes).toEqual(['public line']);
    expect(deriveDownloadState(d.releases)).toBe('prerelease-available');
  });
  it('is deterministic', () => {
    const t = { 'v2026.12.16': entry('withdrawn'), 'v2026.12.22': entry('draft') };
    const g = fakeGit({ 'v2026.12.16': info, 'v2026.12.22': info });
    expect(JSON.stringify(buildReleasesData(g, t))).toBe(JSON.stringify(buildReleasesData(g, t)));
  });
});

describe('committed state table', () => {
  it('validates and lists the published beta releases with evidence', () => {
    expect(() => parseStateTable(RELEASE_TABLE)).not.toThrow();
    expect(Object.entries(RELEASE_TABLE).filter(([, e]) => e.state === 'beta').map(([tag]) => tag)).toEqual([
      'v0.0.1-beta.1',
      'v0.0.1-beta.2',
      'v0.0.1-beta.3',
      'v0.0.1-beta.4',
      'v0.0.1-beta.5',
      'v0.0.1-beta.6',
    ]);
  });
  const evidence = { url: 'https://github.com/seyal-org/seyal/releases/tag/v2027.01.10', checked: '2027-01-10' };
  it('cannot make a tag public by editing the state alone: evidence is required', () => {
    expect(() => parseStateTable({ 'v2027.01.10': { state: 'beta' } })).toThrow(/evidence/);
    expect(() => parseStateTable({ 'v2027.01.10': { state: 'stable' } })).toThrow(/evidence/);
    expect(parseStateTable({ 'v2027.01.10': { state: 'beta', evidence } })['v2027.01.10']?.state).toBe('beta');
  });
  it('requires evidence that points at the same tag with a checked date', () => {
    expect(() => parseStateTable({ 'v2027.01.11': { state: 'beta', evidence } })).toThrow(/evidence url/);
    expect(() => parseStateTable({ 'v2027.01.10': { state: 'beta', evidence: { url: evidence.url, checked: 'today' } } })).toThrow();
  });
  it('refuses notes on a non-public state', () => {
    expect(() => parseStateTable({ 'v2026.12.22': { state: 'draft', notes: ['x'] } })).toThrow(/public/);
  });
});

describe('make-releases script', () => {
  it('writes valid, identical output twice', () => {
    const dir = mkdtempSync(join(tmpdir(), 'rel-'));
    const a = join(dir, 'a.json');
    const b = join(dir, 'b.json');
    for (const f of [a, b]) execFileSync('node', ['scripts/make-releases.mjs', '--out', f], { stdio: 'ignore' });
    expect(readFileSync(a, 'utf8')).toBe(readFileSync(b, 'utf8'));
    expect(() => parseReleases(JSON.parse(readFileSync(a, 'utf8')))).not.toThrow();
  });
});
