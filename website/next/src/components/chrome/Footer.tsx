import { FOOTER_NAV } from '@site/nav.ts';
import { RELEASE_PIN, describeBuild } from '@site/release-pin.ts';
import Link from 'next/link';
import styles from './Footer.module.css';

export function Footer() {
  const build = describeBuild(RELEASE_PIN);
  return (
    <footer className={styles.footer}>
      <nav aria-label="Footer" className={styles.inner}>
        {FOOTER_NAV.map((l) =>
          l.external ? (
            <a key={l.href} href={l.href}>
              {l.label}
            </a>
          ) : (
            <Link key={l.href} href={l.href}>
              {l.label}
            </Link>
          ),
        )}
      </nav>
      <p className={styles.pin} title={build.note}>
        Describes build: {build.label}
      </p>
    </footer>
  );
}
