import Link from 'next/link';
import { REPO_URL } from '@site/nav.ts';
import section from '../../home/Section.module.css';
import styles from './Follow.module.css';

/**
 * The closing section. It states the release status as the build pins it: there is no public release, so the calls to
 * action are to follow progress and to read the docs. No install command and no download link to a file. When the
 * Download slice has a release state it feeds this section; until then the link goes to /download/, which explains
 * the development build.
 */
export function Follow() {
  return (
    <section id="follow" className={`${section.section} ${styles.follow}`} aria-labelledby="follow-title">
      <h2 id="follow-title">Seyal is in preview.</h2>
      <p className={styles.lede}>
        There is no public release yet. Watch the repository&rsquo;s releases page on GitHub to hear when the first one ships, or read the docs to see
        what Seyal does today.
      </p>
      <p className={styles.actions}>
        <a className={styles.btn} href={`${REPO_URL}/releases`} rel="noopener noreferrer">
          Watch releases on GitHub
        </a>
        <Link className={styles.secondary} href="/docs/">
          Read the docs
        </Link>
      </p>
      <p className={styles.fine}>
        Steps for the development build are on{' '}
        <Link href="/download/" prefetch={false}>
          Download
        </Link>
        . Everything else is on{' '}
        <Link href="/features/" prefetch={false}>
          Features
        </Link>
        .
      </p>
    </section>
  );
}
