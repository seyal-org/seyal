import Link from 'next/link';
import { DOCS_SIDEBAR, docsPath, navLabel } from '@site/docs-nav.ts';
import { docsPage } from '@site/docs-content.ts';
import styles from './docs.module.css';

/**
 * Grouped docs navigation. Each group is a disclosure: the group holding this page is open, the first group is open on
 * the docs home, the rest are closed (every link is still in the HTML). On narrow screens the whole list sits behind
 * one control. Everything is CSS and HTML, so it works without JavaScript.
 */
export function Sidebar({ slug, title }: { readonly slug: string; readonly title: string }) {
  const link = (s: string) => {
    const page = docsPage(s);
    return (
      <li key={s}>
        <Link href={docsPath(s)} prefetch={false} aria-current={s === slug ? 'page' : undefined}>
          {navLabel(s, page.title)}
        </Link>
      </li>
    );
  };
  const current = DOCS_SIDEBAR.find((g) => g.items.includes(slug)) ?? DOCS_SIDEBAR[0];
  return (
    <div className={styles.side}>
      {/* CSS-only disclosure: closed on narrow screens from the first byte (no layout shift), always open on wide
          ones, and it works without JavaScript. The checkbox is the control; the label is its visible text. */}
      <input id="docs-nav-toggle" type="checkbox" className={styles.toggle} />
      <label htmlFor="docs-nav-toggle" className={styles.toggleLabel}>
        Docs pages: {title}
      </label>
      <nav aria-label="Docs" id="docs-nav">
        {DOCS_SIDEBAR.map((g) => (
          <details key={g.label} className={styles.group} open={g === current}>
            <summary>{g.label}</summary>
            <ul>{g.items.map(link)}</ul>
          </details>
        ))}
      </nav>
    </div>
  );
}
