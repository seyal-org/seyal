import Link from 'next/link';
import { REPO_URL } from '@site/nav.ts';
import { DOWNLOAD_STATE } from '@site/releases.ts';
import type { DownloadState } from '@site/releases-schema.ts';
import section from '../../home/Section.module.css';
import styles from './Follow.module.css';

/**
 * The closing section uses the pinned release state. Installation details live on /download/.
 */
export function Follow({ releaseState = DOWNLOAD_STATE }: { releaseState?: DownloadState } = {}) {
  const publicRelease = releaseState !== 'no-public-release';
  const stable = releaseState === 'stable';
  return (
    <section id="follow" className={`${section.section} ${styles.follow}`} aria-labelledby="follow-title">
      <h2 id="follow-title">{stable ? 'Seyal is available.' : publicRelease ? 'Seyal is in public beta.' : 'Seyal is in preview.'}</h2>
      <p className={styles.lede}>
        {publicRelease
          ? stable
            ? 'The stable release is available for Apple Silicon Macs. Read the installation steps before trying it.'
            : 'The public beta is available for Apple Silicon Macs. Read the installation steps before trying it.'
          : 'There is no public release yet. Watch the releases page on GitHub to hear when the first one ships, or read the docs to see what Seyal does today.'}
      </p>
      <p className={styles.actions}>
        {publicRelease ? (
          <Link prefetch={false} className={styles.btn} href="/download/">
            {stable ? 'Download Seyal' : 'Download the beta'}
          </Link>
        ) : (
          <a className={styles.btn} href={`${REPO_URL}/releases`} rel="noopener noreferrer">
            Watch releases on GitHub
          </a>
        )}
        <Link prefetch={false} className={styles.secondary} href="/docs/">
          Read the docs
        </Link>
      </p>
      <p className={styles.fine}>
        Install and build details are on{' '}
        <Link href="/download/" prefetch={false}>
          Download
        </Link>
        . More detail is on{' '}
        <Link href="/features/" prefetch={false}>
          Features
        </Link>
        .
      </p>
    </section>
  );
}
