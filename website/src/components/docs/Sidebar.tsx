import Link from 'next/link';
import { DOCS_SIDEBAR, docsPath } from '@site/docs-nav.ts';
import { docsPage } from '@site/docs-content.ts';
import styles from './docs.module.css';

/** Grouped docs navigation (one "Start here" group first, no second shortcut list); collapsible on narrow screens. */
export function Sidebar({ slug, title }: { readonly slug: string; readonly title: string }) {
  const link = (s: string) => (
    <li key={s}>
      <Link href={docsPath(s)} prefetch={false} aria-current={s === slug ? 'page' : undefined}>
        {docsPage(s).title}
      </Link>
    </li>
  );
  return (
    <div className={`${styles.card} ${styles.side}`}>
      {/* CSS-only disclosure: closed on narrow screens from the first byte (no layout shift), always open on wide
          ones, and it works without JavaScript. The checkbox is the control; the label is its visible text. */}
      <input id="docs-nav-toggle" type="checkbox" className={styles.toggle} />
      <label htmlFor="docs-nav-toggle" className={styles.toggleLabel}>
        Docs pages: {title}
      </label>
      <nav aria-label="Docs" id="docs-nav">
        {DOCS_SIDEBAR.map((g) => (
          <div key={g.label}>
            <p className={styles.gl}>{g.label}</p>
            <ul>{g.items.map(link)}</ul>
          </div>
        ))}
      </nav>
    </div>
  );
}
