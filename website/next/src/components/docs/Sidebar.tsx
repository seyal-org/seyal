import Link from 'next/link';
import { DOCS_SIDEBAR, START_HERE, docsPath } from '@site/docs-nav.ts';
import { docsPage } from '@site/docs-content.ts';
import { NavDisclosure } from './NavDisclosure';
import styles from './docs.module.css';

/** Grouped docs navigation with the "Start here" shortcuts first; collapsible on narrow screens. */
export function Sidebar({ slug, title }: { readonly slug: string; readonly title: string }) {
  const link = (s: string) => (
    <li key={s}>
      <Link href={docsPath(s)} prefetch={false} aria-current={s === slug ? 'page' : undefined}>
        {docsPage(s).title}
      </Link>
    </li>
  );
  return (
    <NavDisclosure label={`Docs pages: ${title}`} className={`${styles.card} ${styles.side}`}>
      <nav aria-label="Docs">
        <div className={styles.start}>
          <p className={styles.gl}>Start here</p>
          <ul>{START_HERE.map(link)}</ul>
        </div>
        {DOCS_SIDEBAR.map((g) => (
          <div key={g.label}>
            <p className={styles.gl}>{g.display ?? g.label}</p>
            <ul>{g.items.map(link)}</ul>
          </div>
        ))}
      </nav>
    </NavDisclosure>
  );
}
