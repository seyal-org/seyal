import { BUILD_COMMANDS, DOWNLOAD_SOURCES, ISSUE_26_URL, RELEASES_URL, installOptions } from '@site/download.ts';
import type { DownloadState, Release } from '@site/releases-schema.ts';
import Link from 'next/link';
import { Inline } from './Inline';
import { Page } from './Page';
import { PageHead } from './PageHead';
import { Sources } from './Sources';
import { StateChip } from './StateChip';
import styles from './info.module.css';

// The Download page for one state. Everything that installs something (commands, archive or cask
// instructions) comes from `installOptions`, which is empty without a public release.
export function DownloadBody({ state, releases }: { state: DownloadState; releases: readonly Release[] }) {
  const options = installOptions(state, releases);
  return (
    <Page>
      <PageHead title="Download." sub="Install, update, uninstall.">
        {state === 'no-public-release'
          ? 'Nothing can be installed today except by building from source.'
          : 'Seyal runs on Apple Silicon Macs. Check your Mac, then pick a channel.'}
      </PageHead>

      {state === 'no-public-release' ? (
        <section className={styles.split} aria-labelledby="not-yet">
          <div className={`${styles.card} ${styles.copy}`}>
            <StateChip tone="neutral">Not yet released</StateChip>
            <h2 id="not-yet">
              No public release yet.<span>The first beta waits on signing.</span>
            </h2>
            <p>
              The first public beta waits on developer signing, notarization and build provenance (issue #26). The December 16
              download was withdrawn.
            </p>
            <p>To follow progress, watch the releases page or the issue. Nothing there can be installed yet.</p>
            <div className={styles.btns}>
              <a className={`${styles.btn} ${styles.pri}`} href={RELEASES_URL}>
                Follow releases
              </a>
              <a className={styles.btn} href={ISSUE_26_URL}>
                Follow issue #26
              </a>
              <Link prefetch={false} className={styles.btn} href="/docs/help/release-status/">
                Read release status
              </Link>
            </div>
          </div>
          <MacCheck />
        </section>
      ) : (
        <>
          {options.map((o, i) => (
            <section key={o.channel} className={`${styles.card} ${styles.panel}`} aria-labelledby={`ch-${o.channel}`}>
              <StateChip tone={o.channel === 'stable' ? 'ok' : 'preview'}>
                {o.channel === 'stable' ? 'Stable' : 'Beta'}
              </StateChip>
              <h2 id={`ch-${o.channel}`} className={styles.h3}>
                {o.channel === 'stable' ? 'Stable' : i === 0 ? 'Beta' : 'Beta (secondary)'} {o.tag}
              </h2>
              {o.channel === 'beta' && (
                <p className={styles.callout}>
                  This beta is ad-hoc signed and not notarized. macOS blocks it on first launch; read the release notes before installing.
                </p>
              )}
              <p>
                App ZIP and <code>SHA256SUMS</code> from the{' '}
                <a href={o.releaseUrl}>{o.tag} release page</a>. Verify before you move <code>Seyal.app</code> to{' '}
                <code>/Applications</code>.
              </p>
              <pre className={styles.code}>{o.verify}</pre>
              <p>Or with Homebrew:</p>
              <pre className={styles.code}>{o.cask}</pre>
              <p className={styles.callout}>
                A checksum is not notarization or provenance. It shows your file is the published one, not who built it. Public
                signing, notarization and provenance are tracked in <a href={ISSUE_26_URL}>issue #26</a>.
              </p>
              <Sources paths={[DOWNLOAD_SOURCES.install]} />
            </section>
          ))}
          <MacCheck />
        </>
      )}

      {state === 'no-public-release' && (
        <section id="build" className={styles.split} aria-labelledby="build-h">
          <div className={`${styles.card} ${styles.panel}`}>
            <h2 id="build-h" className={styles.h3}>
              Build from source
            </h2>
            <p>
              Needs Rust (pinned by <code>rust-toolchain.toml</code>), Python 3.11 or later and Zig 0.17.1 for libghostty-vt.{' '}
              <code>make setup</code> installs Zig into <code>.tools/</code> when the one on PATH is not exact. From a checkout of
              the repository:
            </p>
            <pre className={styles.code}>{BUILD_COMMANDS}</pre>
            <p>
              <code>make help</code> lists every target. A source build is ad-hoc signed and not notarized.
            </p>
            <Sources paths={[DOWNLOAD_SOURCES.readme]} />
          </div>
          <NotAvailable />
        </section>
      )}
      {state !== 'no-public-release' && (
        <section className={styles.split}>
          <NotAvailable />
        </section>
      )}

      <section className={styles.split} aria-label="Update and uninstall">
        <div className={`${styles.card} ${styles.panel}`}>
          <h2 className={styles.h3}>Update</h2>
          <p>
            Seyal checks for a newer release only when you ask, and it never downloads or installs anything. Before restarting
            the service, save your work and read how session restore behaves.
          </p>
          <Sources paths={[DOWNLOAD_SOURCES.updates]} />
        </div>
        <div className={`${styles.card} ${styles.panel}`}>
          <h2 className={styles.h3}>Uninstall</h2>
          <p>
            Run <code>seyal --stop-all</code>. It ends all shells. Then remove the app. Settings stay in{' '}
            <code>~/.config/seyal/config.toml</code> and state stays in <code>~/.local/state/seyal-next</code> until you delete
            them.
          </p>
          <Sources paths={[DOWNLOAD_SOURCES.install, DOWNLOAD_SOURCES.support]} />
        </div>
      </section>
      <section className={`${styles.card} ${styles.panel}`} aria-labelledby="headless">
        <h2 id="headless" className={styles.h3}>
          Headless Core
        </h2>
        <p>
          <Inline text="`seyald`, `seyalctl` and `seyal-mcp` run from a source build." /> See the{' '}
          <Link prefetch={false} href="/docs/reference/headless/">headless runtime</Link> guide.
        </p>
      </section>
    </Page>
  );
}

function MacCheck() {
  return (
    <div className={`${styles.card} ${styles.panel}`}>
      <h2 className={styles.h3}>Check your Mac</h2>
      <p>
        Seyal needs Apple Silicon. Run this and expect <code>arm64</code>.
      </p>
      <pre className={styles.code}>uname -m</pre>
      <p className={styles.note}>The app declares macOS 12 as its minimum and was tested on macOS 27.</p>
      <Sources paths={['website/src/content/docs/index.md', DOWNLOAD_SOURCES.install]} />
    </div>
  );
}

function NotAvailable() {
  return (
    <div className={`${styles.card} ${styles.panel}`}>
      <h2 className={styles.h3}>Not available</h2>
      <table className={styles.kv}>
        <tbody>
          <tr>
            <th scope="row">Intel Mac</th>
            <td>No verified desktop build.</td>
          </tr>
          <tr>
            <th scope="row">Linux desktop</th>
            <td>Core and tests only, in a container.</td>
          </tr>
          <tr>
            <th scope="row">Windows</th>
            <td>Unsupported.</td>
          </tr>
        </tbody>
      </table>
      <Sources paths={[DOWNLOAD_SOURCES.platforms]} />
    </div>
  );
}
