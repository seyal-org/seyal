import Link from 'next/link';
import { DOWNLOAD_STATE } from '@site/releases.ts';
import type { DownloadState } from '@site/releases-schema.ts';
import { CellField } from './cellfield/CellField';
import styles from './Hero.module.css';

/**
 * Home hero. Everything a visitor, crawler or agent needs is plain server-rendered HTML: the h1, the
 * sentence under it, the buttons and the honest status line.
 * The terminal word is CSS text (`.staticWord`) until the WebGL layer has drawn its first frame.
 * The copy avoids unmeasured adjectives (see PRODUCTION-PLAN section 2: "fast" needs a measurement link).
 */
export function Hero({ releaseState = DOWNLOAD_STATE }: { releaseState?: DownloadState } = {}) {
  const status = releaseState === 'stable'
    ? 'Stable release for macOS on Apple Silicon.'
    : releaseState === 'prerelease-available'
      ? 'Public beta for macOS on Apple Silicon. Signed and notarized by Apple.'
      : 'Preview for macOS on Apple Silicon. No public release yet.';
  return (
      <section className={styles.hero} aria-labelledby="hero-title">
        <div className={styles.term}>
          <div className={styles.tbar} aria-hidden="true">
            <i className={styles.red} />
            <i className={styles.yellow} />
            <i className={styles.green} />
            <span className={styles.ttl} translate="no">
              seyal
            </span>
          </div>
          <div className={styles.tbody} data-layer="static" aria-hidden="true">
            <div className={styles.staticWord} data-prompt="$ seyal" data-word="Seyal" />
            <CellField />
          </div>
        </div>
        <div className={styles.copy}>
          <h1 id="hero-title">The terminal that keeps your work running.</h1>
          <p className={styles.lede}>
            A native terminal for macOS. Your shells and builds share one window; choose to keep them running when you close it.
          </p>
          <p className={styles.actions}>
            {releaseState !== 'no-public-release' && (
              <Link prefetch={false} className={styles.btn} href="/download/">
                Download for Mac
              </Link>
            )}
            <a className={releaseState === 'no-public-release' ? styles.btn : styles.docs} href="#compare">
              See the difference
            </a>
            <Link prefetch={false} className={styles.docs} href="/docs/">
              Read the docs
            </Link>
          </p>
          <p className={styles.fine}>
            {status}
          </p>
        </div>
      </section>
  );
}
