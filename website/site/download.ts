import { doc } from './sources.ts';
import { REPO_URL } from './nav.ts';
import { latestIn, type DownloadState, type Release } from './releases-schema.ts';

// What the Download page may show, per state. The ONLY way to obtain an install command or a download
// link is `installOptions`, which returns nothing while no public release exists. Commands are copied
// from website/src/content/docs/start/install.md.

export const RELEASES_URL = `${REPO_URL}/releases`;
export const PROVENANCE_GUIDE = `${REPO_URL}/blob/main/docs/homebrew.md#verify-public-release-evidence`;
export const README_BUILD_SOURCE = 'README.md';

export type InstallOption = {
  readonly channel: 'beta' | 'stable';
  readonly tag: string;
  readonly releaseUrl: string;
  /** The app ZIP itself; the name is the one the release workflow uploads (published-releases.ts requires it). */
  readonly zipUrl: string;
  readonly checksumUrl: string;
  /** App bundle inside the ZIP (docs/homebrew.md, Release artifacts). */
  readonly app: 'Seyal.app' | 'Seyal Beta.app';
  readonly verify: string;
  readonly cask: string;
};

const VERIFY = 'cd ~/Downloads\nshasum -a 256 -c SHA256SUMS';

const assetUrl = (tag: string, name: string): string => `${RELEASES_URL}/download/${tag}/${name}`;
const assets = (tag: string) => ({
  zipUrl: assetUrl(tag, `Seyal-${tag.slice(1)}-darwin-arm64.app.zip`),
  checksumUrl: assetUrl(tag, 'SHA256SUMS'),
});

export const releaseUrlFor = (tag: string): string => `${RELEASES_URL}/tag/${tag}`;

/**
 * Install options for the state, primary first. Empty when no public release exists: callers render no
 * command, no link to an archive and no button. `stable` lists the beta second when one is public.
 */
export function installOptions(state: DownloadState, releases: readonly Release[]): readonly InstallOption[] {
  if (state === 'no-public-release') return [];
  const out: InstallOption[] = [];
  const stable = latestIn(releases, 'stable');
  const beta = latestIn(releases, 'beta');
  if (stable) {
    out.push({
      channel: 'stable',
      app: 'Seyal.app',
      tag: stable.tag,
      releaseUrl: releaseUrlFor(stable.tag),
      ...assets(stable.tag),
      verify: VERIFY,
      cask: 'brew install --cask seyal-org/tap/seyal',
    });
  }
  if (beta) {
    out.push({
      channel: 'beta',
      app: 'Seyal Beta.app',
      tag: beta.tag,
      releaseUrl: releaseUrlFor(beta.tag),
      ...assets(beta.tag),
      verify: VERIFY,
      cask: 'brew install --cask seyal-org/tap/seyal@beta',
    });
  }
  return out;
}

/** Repository files the page rests on (checked by tests). */
export const DOWNLOAD_SOURCES = {
  install: doc('start/install.md'),
  updates: doc('help/updates.md'),
  platforms: doc('help/platforms.md'),
  releaseStatus: doc('help/release-status.md'),
  support: doc('help/support.md'),
  readme: README_BUILD_SOURCE,
} as const;

export const BUILD_COMMANDS = [
  'make run       # release build, then start seyal-term',
  'make check     # fmt, clippy, licences, boundaries (no tests)',
  'make test      # unit and light integration tests',
  'make bundle    # macOS: target/*.app, ad-hoc signed, not notarized',
].join('\n');
