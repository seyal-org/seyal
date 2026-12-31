import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { ChangelogBody } from '@/components/info/ChangelogBody';
import { DownloadBody } from '@/components/info/DownloadBody';
import { installOptions } from '@site/download.ts';
import { deriveDownloadState, type Release } from '@site/releases-schema.ts';
import { RELEASES } from '@site/releases.ts';

const r = (tag: string, state: Release['state']): Release => ({ tag, date: '2026-12-30', commit: 'abc123456', state });

const FIXTURES = {
  none: [r('v2026.12.22', 'draft'), r('v2026.12.16', 'withdrawn')],
  empty: [] as Release[],
  beta: [r('v2027.01.05', 'beta'), r('v2026.12.22', 'draft')],
  stable: [r('v2027.02.01', 'stable'), r('v2027.01.05', 'beta')],
};

// Anything that installs: commands, archive names, checksum steps, package manager lines.
const INSTALL_LIKE = /brew\b|--cask|\.zip|SHA256SUMS|shasum|releases\/download|releases\/tag|Homebrew|Verify before/i;

const html = (rs: readonly Release[]) => renderToStaticMarkup(<DownloadBody state={deriveDownloadState(rs)} releases={rs} />);

describe('Download page by state', () => {
  it('renders nothing install-like with no public release (drafts and withdrawn only)', () => {
    for (const rs of [FIXTURES.none, FIXTURES.empty]) {
      const out = html(rs);
      expect(out).not.toMatch(INSTALL_LIKE);
      expect(out).toContain('No public release yet.');
      expect(out).toContain('Not yet released');
      expect(out).toContain('Follow releases');
      expect(out).toContain('Build from source');
      expect(out).not.toContain('<button');
    }
  });
  it('gives no install options in that state', () => {
    expect(installOptions('no-public-release', [r('v2027.01.05', 'beta')])).toEqual([]);
  });
  it('renders the beta channel only for prerelease-available', () => {
    const out = html(FIXTURES.beta);
    expect(out).toContain('Seyal Beta.app');
    expect(out).toContain('notarized by Apple');
    expect(out).not.toMatch(/ad-hoc|not notarized/);
    expect(out).toContain('brew install --cask seyal-org/tap/seyal@beta');
    expect(out).not.toContain('install --cask seyal-org/tap/seyal<');
    expect(out).toContain('shasum -a 256 -c SHA256SUMS');
    expect(out).toContain('verify the build provenance');
    expect(out).toContain('/releases/tag/v2027.01.05');
    expect(out).toContain('/releases/download/v2027.01.05/Seyal-2027.01.05-darwin-arm64.app.zip');
    expect(out).toContain('/releases/download/v2027.01.05/SHA256SUMS');
    expect(out).not.toContain('No public release yet.');
    expect(out).not.toContain('Build from source');
  });
  it('renders stable first and beta second for stable', () => {
    const out = html(FIXTURES.stable);
    const stable = out.indexOf('brew install --cask seyal-org/tap/seyal<');
    const beta = out.indexOf('seyal@beta');
    expect(stable).toBeGreaterThan(-1);
    expect(beta).toBeGreaterThan(stable);
    expect(out).toContain('Beta (secondary)');
  });
  it('never shows a draft or withdrawn tag as a download', () => {
    for (const rs of Object.values(FIXTURES)) {
      const out = html(rs);
      expect(out).not.toContain('releases/tag/v2026.12.22');
      expect(out).not.toContain('releases/tag/v2026.12.16');
    }
  });
  it('has no inline style attributes', () => {
    for (const rs of Object.values(FIXTURES)) expect(html(rs)).not.toMatch(/\sstyle=/);
  });
});

describe('Changelog', () => {
  it('shows the no-releases state', () => {
    const out = renderToStaticMarkup(<ChangelogBody releases={[]} />);
    expect(out).toContain('No releases yet.');
    expect(out).toContain('Shareable agent teams');
    expect(out).not.toMatch(INSTALL_LIKE);
  });
  it('lists states without notes for drafts and withdrawn tags', () => {
    const out = renderToStaticMarkup(<ChangelogBody releases={FIXTURES.none} />);
    expect(out).toContain('Contributor draft');
    expect(out).toContain('Withdrawn');
    expect(out).not.toMatch(INSTALL_LIKE);
  });
  it('shows public notes', () => {
    const out = renderToStaticMarkup(<ChangelogBody releases={[{ ...r('v2027.01.05', 'beta'), notes: ['A public line'] }]} />);
    expect(out).toContain('A public line');
    expect(out).toContain('>Beta<');
  });
});

describe('release data of this build', () => {
  it('parses and offers the published beta today', () => {
    expect(deriveDownloadState(RELEASES.releases)).toBe('prerelease-available');
  });
});
